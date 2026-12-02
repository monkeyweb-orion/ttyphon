use std::collections::HashMap;
use std::io::Read;
use std::sync::Arc;

use flate2::read::ZlibDecoder;

/// Maximum decoded RGBA image buffer size (16 MiB) to guard against OOM DoS.
const MAX_IMAGE_BYTES: usize = 16 * 1024 * 1024;
/// Maximum raw base64 payload accumulated across chunks (24 MiB).
const MAX_ACCUMULATED_PAYLOAD: usize = 24 * 1024 * 1024;
/// Maximum stored images and active placements per terminal pane.
const MAX_STORED_IMAGES: usize = 64;
const MAX_PLACEMENTS: usize = 64;

#[derive(Debug, Clone)]
pub struct StoredImage {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// An inline image placed at absolute scrollback+grid coordinates `(abs_row, col)`.
#[derive(Debug, Clone)]
pub struct ImagePlacement {
    pub image_id: u32,
    pub abs_row: usize,
    pub col: usize,
    pub cols: usize,
    pub rows: usize,
    pub pixel_w: u32,
    pub pixel_h: u32,
    pub rgba: Arc<Vec<u8>>,
}

#[derive(Debug, Default)]
struct PendingChunk {
    params: HashMap<String, String>,
    payload: Vec<u8>,
}

/// Streaming Kitty Graphics Protocol state machine (`ESC _ G <params> ; <base64> ESC \`).
/// Supports RGB (`f=24`), RGBA (`f=32`), PNG (`f=100`), zlib compression (`o=z`),
/// multi-chunk uploads (`m=1`/`m=0`), queries (`a=q`), transmit/display (`a=t`/`a=T`/`a=p`),
/// and deletion (`a=d`).
#[derive(Debug, Default)]
pub struct GraphicsStore {
    next_id: u32,
    images: HashMap<u32, StoredImage>,
    pub placements: Vec<ImagePlacement>,
    pending: Option<PendingChunk>,
}

/// Result of processing a single Kitty Graphics APC payload.
pub struct GraphicsOutcome {
    pub response: Option<Vec<u8>>,
    /// Number of rows/cols to advance cursor if an image was placed (when `C=0`).
    pub advance_rows: usize,
    pub advance_col: Option<usize>,
}

impl GraphicsStore {
    pub fn clear(&mut self) {
        self.images.clear();
        self.placements.clear();
        self.pending = None;
    }

    pub fn shift_on_scrollback_evict(&mut self) {
        self.placements.retain_mut(|p| {
            if p.abs_row == 0 {
                if p.rows <= 1 {
                    return false;
                }
                p.rows -= 1;
                true
            } else {
                p.abs_row -= 1;
                true
            }
        });
    }

    /// Processes a single APC body starting after `ESC _ G` (without the leading `G`).
    pub fn handle_kitty_apc(
        &mut self,
        body: &[u8],
        cursor_abs_row: usize,
        cursor_col: usize,
        term_cols: usize,
    ) -> GraphicsOutcome {
        let (meta_bytes, payload_bytes) = match body.iter().position(|&b| b == b';') {
            Some(pos) => (&body[..pos], &body[pos + 1..]),
            None => (body, &[][..]),
        };

        let meta_str = std::str::from_utf8(meta_bytes).unwrap_or("");
        let mut params = parse_kv_params(meta_str);
        let more_chunks = params.get("m").map(|v| v == "1").unwrap_or(false);

        if let Some(mut chunk) = self.pending.take() {
            // Continuation chunk: merge any newly specified keys and append base64 payload
            for (k, v) in params {
                chunk.params.entry(k).or_insert(v);
            }
            if chunk.payload.len() + payload_bytes.len() <= MAX_ACCUMULATED_PAYLOAD {
                chunk.payload.extend_from_slice(payload_bytes);
            } else {
                return GraphicsOutcome {
                    response: make_reply(0, 0, "EINVAL:payload too large"),
                    advance_rows: 0,
                    advance_col: None,
                };
            }
            if more_chunks {
                self.pending = Some(chunk);
                return GraphicsOutcome {
                    response: None,
                    advance_rows: 0,
                    advance_col: None,
                };
            }
            return self.execute_command(
                chunk.params,
                &chunk.payload,
                cursor_abs_row,
                cursor_col,
                term_cols,
            );
        }

        if more_chunks {
            let mut payload = Vec::with_capacity(payload_bytes.len().min(MAX_ACCUMULATED_PAYLOAD));
            if payload_bytes.len() <= MAX_ACCUMULATED_PAYLOAD {
                payload.extend_from_slice(payload_bytes);
            }
            self.pending = Some(PendingChunk { params, payload });
            return GraphicsOutcome {
                response: None,
                advance_rows: 0,
                advance_col: None,
            };
        }

        self.execute_command(
            std::mem::take(&mut params),
            payload_bytes,
            cursor_abs_row,
            cursor_col,
            term_cols,
        )
    }

    fn execute_command(
        &mut self,
        params: HashMap<String, String>,
        payload_b64: &[u8],
        cursor_abs_row: usize,
        cursor_col: usize,
        term_cols: usize,
    ) -> GraphicsOutcome {
        let action = params.get("a").map(String::as_str).unwrap_or("T");
        let quiet = params
            .get("q")
            .and_then(|v| v.parse::<u8>().ok())
            .unwrap_or(0);
        let req_id = params
            .get("i")
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0);

        match action {
            "q" => {
                // Query support: confirm Kitty Graphics support
                let resp = if quiet >= 1 {
                    None
                } else {
                    make_reply(req_id, quiet, "OK")
                };
                GraphicsOutcome {
                    response: resp,
                    advance_rows: 0,
                    advance_col: None,
                }
            }
            "d" => {
                let d_mode = params.get("d").map(String::as_str).unwrap_or("a");
                match d_mode {
                    "i" | "I" if req_id > 0 => {
                        self.placements.retain(|p| p.image_id != req_id);
                        if d_mode == "I" {
                            self.images.remove(&req_id);
                        }
                    }
                    _ => {
                        self.placements.clear();
                        if d_mode == "A" {
                            self.images.clear();
                        }
                    }
                }
                GraphicsOutcome {
                    response: None,
                    advance_rows: 0,
                    advance_col: None,
                }
            }
            "p" => {
                let Some(img) = self.images.get(&req_id).cloned() else {
                    return GraphicsOutcome {
                        response: make_reply(req_id, quiet, "ENOENT:image not found"),
                        advance_rows: 0,
                        advance_col: None,
                    };
                };
                self.place_image(&img, &params, cursor_abs_row, cursor_col, term_cols, quiet)
            }
            "t" | "T" => {
                let decoded = match decode_kitty_image(&params, payload_b64) {
                    Ok(img) => img,
                    Err(err) => {
                        return GraphicsOutcome {
                            response: make_reply(req_id, quiet, &err),
                            advance_rows: 0,
                            advance_col: None,
                        };
                    }
                };
                let id = if req_id > 0 {
                    req_id
                } else {
                    self.next_id = self.next_id.wrapping_add(1).max(1);
                    self.next_id
                };
                let stored = StoredImage {
                    id,
                    width: decoded.0,
                    height: decoded.1,
                    rgba: Arc::new(decoded.2),
                };
                if self.images.len() >= MAX_STORED_IMAGES && !self.images.contains_key(&id) {
                    if let Some(&oldest) = self.images.keys().next() {
                        self.images.remove(&oldest);
                    }
                }
                self.images.insert(id, stored.clone());

                if action == "t" {
                    GraphicsOutcome {
                        response: make_reply(id, quiet, "OK"),
                        advance_rows: 0,
                        advance_col: None,
                    }
                } else {
                    self.place_image(
                        &stored,
                        &params,
                        cursor_abs_row,
                        cursor_col,
                        term_cols,
                        quiet,
                    )
                }
            }
            _ => GraphicsOutcome {
                response: None,
                advance_rows: 0,
                advance_col: None,
            },
        }
    }

    fn place_image(
        &mut self,
        img: &StoredImage,
        params: &HashMap<String, String>,
        cursor_abs_row: usize,
        cursor_col: usize,
        term_cols: usize,
        quiet: u8,
    ) -> GraphicsOutcome {
        // Approximate cell geometry (8x16 px fallback) when explicit `c`/`r` are omitted
        let req_cols = params.get("c").and_then(|v| v.parse::<usize>().ok());
        let req_rows = params.get("r").and_then(|v| v.parse::<usize>().ok());

        let (cols, rows) = match (req_cols, req_rows) {
            (Some(c), Some(r)) => (c.max(1), r.max(1)),
            (Some(c), None) => {
                let c = c.max(1);
                let aspect = img.height as f32 / img.width.max(1) as f32;
                let r = ((c as f32 * 0.5) * aspect).ceil().max(1.0) as usize;
                (c, r)
            }
            (None, Some(r)) => {
                let r = r.max(1);
                let aspect = img.width as f32 / img.height.max(1) as f32;
                let c = ((r as f32 * 2.0) * aspect).ceil().max(1.0) as usize;
                (c, r)
            }
            (None, None) => {
                let c = ((img.width as f32 / 9.0).ceil() as usize).clamp(1, term_cols.max(1));
                let r = ((img.height as f32 / 18.0).ceil() as usize).max(1);
                (c, r)
            }
        };

        let cols = cols.min(term_cols.saturating_sub(cursor_col).max(1));
        if self.placements.len() >= MAX_PLACEMENTS {
            self.placements.remove(0);
        }
        self.placements.push(ImagePlacement {
            image_id: img.id,
            abs_row: cursor_abs_row,
            col: cursor_col,
            cols,
            rows,
            pixel_w: img.width,
            pixel_h: img.height,
            rgba: img.rgba.clone(),
        });

        let no_cursor_move = params.get("C").map(|v| v == "1").unwrap_or(false);
        GraphicsOutcome {
            response: make_reply(img.id, quiet, "OK"),
            advance_rows: if no_cursor_move { 0 } else { rows },
            advance_col: if no_cursor_move {
                None
            } else {
                Some((cursor_col + cols).min(term_cols.saturating_sub(1)))
            },
        }
    }
}

fn parse_kv_params(meta: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in meta.split(',') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    map
}

fn make_reply(id: u32, quiet: u8, status: &str) -> Option<Vec<u8>> {
    if quiet >= 2 || (quiet == 1 && status == "OK") {
        return None;
    }
    if id > 0 {
        Some(format!("\x1b_Gi={id};{status}\x1b\\").into_bytes())
    } else {
        Some(format!("\x1b_G;{status}\x1b\\").into_bytes())
    }
}

fn decode_kitty_image(
    params: &HashMap<String, String>,
    payload_b64: &[u8],
) -> Result<(u32, u32, Vec<u8>), String> {
    let mut raw = super::parser::decode_base64(payload_b64)
        .ok_or_else(|| "EINVAL:invalid base64 payload".to_string())?;

    if params.get("o").map(String::as_str) == Some("z") {
        let mut decoder = ZlibDecoder::new(raw.as_slice());
        let mut inflated = Vec::new();
        let mut limited = (&mut decoder).take((MAX_IMAGE_BYTES + 1) as u64);
        limited
            .read_to_end(&mut inflated)
            .map_err(|_| "EINVAL:zlib decompression failed".to_string())?;
        if inflated.len() > MAX_IMAGE_BYTES {
            return Err("EINVAL:decompressed image exceeds limit".to_string());
        }
        raw = inflated;
    }

    let format = params
        .get("f")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(32);

    match format {
        100 => decode_png_rgba(&raw),
        32 => {
            let w = params
                .get("s")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let h = params
                .get("v")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let expected = (w as usize)
                .checked_mul(h as usize)
                .and_then(|px| px.checked_mul(4))
                .ok_or_else(|| "EINVAL:dimensions overflow".to_string())?;
            if w == 0 || h == 0 || expected > MAX_IMAGE_BYTES || raw.len() < expected {
                return Err("EINVAL:invalid RGBA dimensions or length".to_string());
            }
            raw.truncate(expected);
            Ok((w, h, raw))
        }
        24 => {
            let w = params
                .get("s")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let h = params
                .get("v")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(0);
            let pixels = (w as usize)
                .checked_mul(h as usize)
                .ok_or_else(|| "EINVAL:dimensions overflow".to_string())?;
            let expected_rgb = pixels
                .checked_mul(3)
                .ok_or_else(|| "EINVAL:dimensions overflow".to_string())?;
            let expected_rgba = pixels
                .checked_mul(4)
                .ok_or_else(|| "EINVAL:dimensions overflow".to_string())?;
            if w == 0 || h == 0 || expected_rgba > MAX_IMAGE_BYTES || raw.len() < expected_rgb {
                return Err("EINVAL:invalid RGB dimensions or length".to_string());
            }
            let mut rgba = Vec::with_capacity(expected_rgba);
            for chunk in raw[..expected_rgb].chunks_exact(3) {
                rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            Ok((w, h, rgba))
        }
        _ => Err(format!("EINVAL:unsupported format f={format}")),
    }
}

fn decode_png_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("EINVAL:PNG header error: {e}"))?;
    let info = reader.info();
    let w = info.width;
    let h = info.height;
    let rgba_len = (w as usize)
        .checked_mul(h as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| "EINVAL:PNG dimensions overflow".to_string())?;
    if w == 0 || h == 0 || rgba_len > MAX_IMAGE_BYTES {
        return Err("EINVAL:PNG exceeds size limit".to_string());
    }

    let mut buf = vec![0u8; reader.output_buffer_size().unwrap_or(rgba_len)];
    let frame = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("EINVAL:PNG decode error: {e}"))?;
    let data = &buf[..frame.buffer_size()];

    let rgba = match frame.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(rgba_len);
            for c in data.chunks_exact(3) {
                out.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(rgba_len);
            for c in data.chunks_exact(2) {
                out.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(rgba_len);
            for &g in data {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return Err("EINVAL:unsupported PNG color type".to_string()),
    };

    Ok((w, h, rgba))
}

/// Streaming byte splitter that extracts Kitty Graphics APC sequences (`ESC _ G ... ESC \`)
/// while passing all normal terminal bytes straight to the VTE parser.
#[derive(Debug, Default)]
pub struct ApcSplitter {
    state: ApcParseState,
    buf: Vec<u8>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ApcParseState {
    #[default]
    Ground,
    Esc,
    ApcStart,
    ApcBody,
    ApcBodyEsc,
}

pub enum SplitChunk {
    VteBytes(Vec<u8>),
    KittyApc(Vec<u8>),
}

impl ApcSplitter {
    pub fn push(&mut self, bytes: &[u8]) -> Vec<SplitChunk> {
        let mut out = Vec::new();
        let mut vte_buf = Vec::with_capacity(bytes.len());

        for &b in bytes {
            match self.state {
                ApcParseState::Ground => {
                    if b == 0x1B {
                        self.state = ApcParseState::Esc;
                    } else {
                        vte_buf.push(b);
                    }
                }
                ApcParseState::Esc => {
                    if b == b'_' {
                        self.state = ApcParseState::ApcStart;
                    } else if b == 0x1B {
                        vte_buf.push(0x1B);
                    } else {
                        vte_buf.push(0x1B);
                        vte_buf.push(b);
                        self.state = ApcParseState::Ground;
                    }
                }
                ApcParseState::ApcStart => {
                    if b == b'G' {
                        if !vte_buf.is_empty() {
                            out.push(SplitChunk::VteBytes(std::mem::take(&mut vte_buf)));
                        }
                        self.buf.clear();
                        self.state = ApcParseState::ApcBody;
                    } else {
                        vte_buf.extend_from_slice(&[0x1B, b'_', b]);
                        self.state = ApcParseState::Ground;
                    }
                }
                ApcParseState::ApcBody => {
                    if b == 0x1B {
                        self.state = ApcParseState::ApcBodyEsc;
                    } else if b == 0x07 {
                        // Also tolerate BEL terminator
                        out.push(SplitChunk::KittyApc(std::mem::take(&mut self.buf)));
                        self.state = ApcParseState::Ground;
                    } else if self.buf.len() < MAX_ACCUMULATED_PAYLOAD {
                        self.buf.push(b);
                    }
                }
                ApcParseState::ApcBodyEsc => {
                    if b == b'\\' {
                        out.push(SplitChunk::KittyApc(std::mem::take(&mut self.buf)));
                        self.state = ApcParseState::Ground;
                    } else {
                        if self.buf.len() + 2 <= MAX_ACCUMULATED_PAYLOAD {
                            self.buf.push(0x1B);
                            self.buf.push(b);
                        }
                        self.state = ApcParseState::ApcBody;
                    }
                }
            }
        }

        if !vte_buf.is_empty() {
            out.push(SplitChunk::VteBytes(vte_buf));
        }
        out
    }
}
