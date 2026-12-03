use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::sync::Arc;

use glow::HasContext;
use glutin::config::{ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext, Version,
};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use raw_window_handle::HasWindowHandle;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

use crate::menu::{MenuEntry, MenuRenderData};
use crate::palette_cmd::CommandPaletteRenderData;
use crate::preferences::PreferencesRenderData;
use crate::renderer::atlas::{GlyphAtlasPacker, ATLAS_SIZE};
use crate::renderer::font::FontAtlas;
use crate::renderer::{
    is_ligature_char, match_highlight_at, mix_rgb, ConfirmDialogRenderData, PaneRenderView,
    RenameTabRenderData, RenderFrame, Renderer, RendererOptions, SearchOverlay, TabBarItem,
    SEARCH_CURRENT_BG, SEARCH_CURRENT_FG, SEARCH_MATCH_BG,
};
use crate::terminal::cell::{CellFlags, Color, CursorShape, Rgb, UnderlineStyle};
use crate::terminal::palette::Palette;
use crate::terminal::PromptStatus;

const VERT_SHADER_330: &str = r#"#version 330 core
layout (location = 0) in vec2 a_pos;
layout (location = 1) in vec2 a_size;
layout (location = 2) in vec2 a_uv_pos;
layout (location = 3) in vec2 a_uv_size;
layout (location = 4) in vec4 a_color;

uniform vec2 u_viewport;

out vec2 v_uv;
out vec4 v_color;

void main() {
    const vec2 corners[6] = vec2[6](
        vec2(0.0, 0.0),
        vec2(1.0, 0.0),
        vec2(0.0, 1.0),
        vec2(1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 1.0)
    );
    vec2 corner = corners[gl_VertexID];
    vec2 px = a_pos + corner * a_size;
    vec2 ndc = (px / u_viewport) * 2.0 - 1.0;
    gl_Position = vec4(ndc.x, -ndc.y, 0.0, 1.0);
    v_uv = a_uv_pos + corner * a_uv_size;
    v_color = a_color;
}
"#;

const FRAG_SHADER_330: &str = r#"#version 330 core
uniform sampler2D u_atlas;

in vec2 v_uv;
in vec4 v_color;

out vec4 o_color;

void main() {
    o_color = texture(u_atlas, v_uv) * v_color;
}
"#;

const VERT_SHADER_ES300: &str = r#"#version 300 es
precision highp float;
layout (location = 0) in vec2 a_pos;
layout (location = 1) in vec2 a_size;
layout (location = 2) in vec2 a_uv_pos;
layout (location = 3) in vec2 a_uv_size;
layout (location = 4) in vec4 a_color;

uniform vec2 u_viewport;

out vec2 v_uv;
out vec4 v_color;

void main() {
    const vec2 corners[6] = vec2[6](
        vec2(0.0, 0.0),
        vec2(1.0, 0.0),
        vec2(0.0, 1.0),
        vec2(1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(0.0, 1.0)
    );
    vec2 corner = corners[gl_VertexID];
    vec2 px = a_pos + corner * a_size;
    vec2 ndc = (px / u_viewport) * 2.0 - 1.0;
    gl_Position = vec4(ndc.x, -ndc.y, 0.0, 1.0);
    v_uv = a_uv_pos + corner * a_uv_size;
    v_color = a_color;
}
"#;

const FRAG_SHADER_ES300: &str = r#"#version 300 es
precision highp float;
uniform sampler2D u_atlas;

in vec2 v_uv;
in vec4 v_color;

out vec4 o_color;

void main() {
    o_color = texture(u_atlas, v_uv) * v_color;
}
"#;

/// Per-instance GPU quad descriptor (12 f32 = 48 bytes).
#[repr(C)]
#[derive(Clone, Copy)]
struct QuadInstance {
    pos: [f32; 2],
    size: [f32; 2],
    uv_pos: [f32; 2],
    uv_size: [f32; 2],
    color: [f32; 4],
}

/// Hardware-accelerated OpenGL 3.3 Core / GLES 3.0 renderer using a single R8 Glyph Atlas
/// and instanced quad rendering (1 draw call per frame for panes, tabs, search bar, and text).
pub struct GpuRenderer {
    gl: glow::Context,
    gl_context: PossiblyCurrentContext,
    gl_surface: Surface<WindowSurface>,
    program: glow::Program,
    vao: glow::VertexArray,
    instance_vbo: glow::Buffer,
    atlas_tex: glow::Texture,
    u_viewport: Option<glow::UniformLocation>,
    font: FontAtlas,
    atlas: GlyphAtlasPacker,
    image_textures: HashMap<(u32, usize), glow::Texture>,
    pending_images: Vec<(glow::Texture, QuadInstance)>,
    bg_instances: Vec<QuadInstance>,
    fg_instances: Vec<QuadInstance>,
    chrome_bg_instances: Vec<QuadInstance>,
    overlay_instances: Vec<QuadInstance>,
    width: u32,
    height: u32,
    padding_x: u32,
    padding_y: u32,
    backend_label: String,
}

impl GpuRenderer {
    pub fn create_with_window(
        event_loop: &ActiveEventLoop,
        window_attrs: WindowAttributes,
        options: &RendererOptions,
        reject_software: bool,
    ) -> Result<(Arc<Window>, Self), String> {
        let pick_config = |configs: Box<dyn Iterator<Item = glutin::config::Config> + '_>| {
            configs
                .reduce(|accum, config| {
                    let t_cfg = config.supports_transparency().unwrap_or(false);
                    let t_acc = accum.supports_transparency().unwrap_or(false);
                    if t_cfg != t_acc {
                        return if t_cfg { config } else { accum };
                    }
                    if config.num_samples() != accum.num_samples() {
                        return if config.num_samples() < accum.num_samples() {
                            config
                        } else {
                            accum
                        };
                    }
                    if config.alpha_size() > accum.alpha_size() {
                        config
                    } else {
                        accum
                    }
                })
                .unwrap()
        };

        let transparent_template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_transparency(true)
            .with_depth_size(0)
            .with_stencil_size(0);

        let build_result = DisplayBuilder::new()
            .with_window_attributes(Some(window_attrs.clone()))
            .build(event_loop, transparent_template, pick_config);

        let (window, gl_config) = match build_result {
            Ok(pair) => pair,
            Err(_) => {
                let fallback_template = ConfigTemplateBuilder::new()
                    .with_alpha_size(8)
                    .with_depth_size(0)
                    .with_stencil_size(0);
                DisplayBuilder::new()
                    .with_window_attributes(Some(window_attrs))
                    .build(event_loop, fallback_template, pick_config)
                    .map_err(|e| format!("GL display/window build failed: {e}"))?
            }
        };

        let window =
            window.ok_or_else(|| "GL display builder did not create a window".to_string())?;
        let raw_window_handle = window
            .window_handle()
            .map_err(|e| format!("Failed to get raw window handle: {e}"))?
            .as_raw();

        let gl_display = gl_config.display();

        let core_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window_handle));
        let gles_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::Gles(Some(Version::new(3, 0))))
            .build(Some(raw_window_handle));

        let (not_current_ctx, is_gles) = unsafe {
            match gl_display.create_context(&gl_config, &core_attrs) {
                Ok(ctx) => (ctx, false),
                Err(_) => {
                    let ctx = gl_display
                        .create_context(&gl_config, &gles_attrs)
                        .map_err(|e| {
                            format!("Failed to create OpenGL 3.3 / GLES 3.0 context: {e}")
                        })?;
                    (ctx, true)
                }
            }
        };

        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        let surface_attrs = window
            .build_surface_attributes(SurfaceAttributesBuilder::<WindowSurface>::new())
            .map_err(|e| format!("Failed to build GL surface attributes: {e}"))?;

        let gl_surface = unsafe {
            gl_display
                .create_window_surface(&gl_config, &surface_attrs)
                .map_err(|e| format!("Failed to create GL window surface: {e}"))?
        };

        let gl_context = not_current_ctx
            .make_current(&gl_surface)
            .map_err(|e| format!("Failed to make GL context current: {e}"))?;

        let _ = gl_surface
            .set_swap_interval(&gl_context, SwapInterval::Wait(NonZeroU32::new(1).unwrap()));

        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| gl_display.get_proc_address(name))
        };

        let gl_renderer_str = unsafe { gl.get_parameter_string(glow::RENDERER) };
        let gl_version_str = unsafe { gl.get_parameter_string(glow::VERSION) };

        if reject_software {
            let lower = gl_renderer_str.to_ascii_lowercase();
            if lower.contains("llvmpipe")
                || lower.contains("softpipe")
                || lower.contains("swrast")
                || lower.contains("lavapipe")
            {
                return Err(format!(
                    "Detected software OpenGL renderer ({gl_renderer_str}); falling back to native CPU softbuffer"
                ));
            }
        }

        let (vert_src, frag_src) = if is_gles {
            (VERT_SHADER_ES300, FRAG_SHADER_ES300)
        } else {
            (VERT_SHADER_330, FRAG_SHADER_330)
        };

        let (program, vao, instance_vbo, atlas_tex, u_viewport) =
            unsafe { Self::init_gl_objects(&gl, vert_src, frag_src, width, height)? };

        let scale = window.scale_factor() as f32;
        let font = FontAtlas::new(options.font_size, options.font_family.as_deref(), scale)?;
        let atlas = GlyphAtlasPacker::new(ATLAS_SIZE);

        let label = format!("GPU ({gl_renderer_str} | {gl_version_str})");

        let mut renderer = Self {
            gl,
            gl_context,
            gl_surface,
            program,
            vao,
            instance_vbo,
            atlas_tex,
            u_viewport,
            font,
            atlas,
            image_textures: HashMap::new(),
            pending_images: Vec::new(),
            bg_instances: Vec::with_capacity(4096),
            fg_instances: Vec::with_capacity(4096),
            chrome_bg_instances: Vec::with_capacity(64),
            overlay_instances: Vec::with_capacity(512),
            width,
            height,
            padding_x: options.padding_x,
            padding_y: options.padding_y,
            backend_label: label,
        };
        renderer.clear_atlas_texture();

        Ok((Arc::new(window), renderer))
    }

    unsafe fn init_gl_objects(
        gl: &glow::Context,
        vert_src: &str,
        frag_src: &str,
        width: u32,
        height: u32,
    ) -> Result<
        (
            glow::Program,
            glow::VertexArray,
            glow::Buffer,
            glow::Texture,
            Option<glow::UniformLocation>,
        ),
        String,
    > {
        let program = gl
            .create_program()
            .map_err(|e| format!("gl.create_program failed: {e}"))?;

        let vert = Self::compile_shader(gl, glow::VERTEX_SHADER, vert_src)?;
        let frag = Self::compile_shader(gl, glow::FRAGMENT_SHADER, frag_src)?;
        gl.attach_shader(program, vert);
        gl.attach_shader(program, frag);
        gl.link_program(program);
        gl.delete_shader(vert);
        gl.delete_shader(frag);

        if !gl.get_program_link_status(program) {
            let log = gl.get_program_info_log(program);
            gl.delete_program(program);
            return Err(format!("OpenGL shader link failed: {log}"));
        }

        let u_viewport = gl.get_uniform_location(program, "u_viewport");
        let u_atlas = gl.get_uniform_location(program, "u_atlas");

        gl.use_program(Some(program));
        gl.uniform_1_i32(u_atlas.as_ref(), 0);

        let vao = gl
            .create_vertex_array()
            .map_err(|e| format!("gl.create_vertex_array failed: {e}"))?;
        let instance_vbo = gl
            .create_buffer()
            .map_err(|e| format!("gl.create_buffer failed: {e}"))?;

        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(instance_vbo));

        let stride = std::mem::size_of::<QuadInstance>() as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
        gl.vertex_attrib_divisor(0, 1);

        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 8);
        gl.vertex_attrib_divisor(1, 1);

        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, stride, 16);
        gl.vertex_attrib_divisor(2, 1);

        gl.enable_vertex_attrib_array(3);
        gl.vertex_attrib_pointer_f32(3, 2, glow::FLOAT, false, stride, 24);
        gl.vertex_attrib_divisor(3, 1);

        gl.enable_vertex_attrib_array(4);
        gl.vertex_attrib_pointer_f32(4, 4, glow::FLOAT, false, stride, 32);
        gl.vertex_attrib_divisor(4, 1);

        let atlas_tex = gl
            .create_texture()
            .map_err(|e| format!("gl.create_texture failed: {e}"))?;
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(atlas_tex));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );

        gl.enable(glow::BLEND);
        // Premultiplied-alpha Porter-Duff SRC_OVER: keeps anti-aliased text crisp on transparent backgrounds
        gl.blend_func_separate(
            glow::SRC_ALPHA,
            glow::ONE_MINUS_SRC_ALPHA,
            glow::ONE,
            glow::ONE_MINUS_SRC_ALPHA,
        );
        gl.viewport(0, 0, width as i32, height as i32);

        Ok((program, vao, instance_vbo, atlas_tex, u_viewport))
    }

    unsafe fn compile_shader(
        gl: &glow::Context,
        shader_type: u32,
        source: &str,
    ) -> Result<glow::Shader, String> {
        let shader = gl
            .create_shader(shader_type)
            .map_err(|e| format!("gl.create_shader failed: {e}"))?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(format!("OpenGL shader compile failed: {log}"));
        }
        Ok(shader)
    }

    fn clear_atlas_texture(&mut self) {
        let sz = self.atlas.size() as usize;
        let mut blank = vec![0u8; sz * sz * 4];
        // Solid 2x2 white RGBA block at (0, 0) for untextured rectangles
        for y in 0..2 {
            for x in 0..2 {
                let p = (y * sz + x) * 4;
                blank[p..p + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }

        unsafe {
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                sz as i32,
                sz as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&blank)),
            );
        }
        self.atlas.needs_full_clear = false;
    }

    #[inline]
    fn rgb_to_f32(c: Rgb) -> [f32; 4] {
        [
            c.r as f32 / 255.0,
            c.g as f32 / 255.0,
            c.b as f32 / 255.0,
            1.0,
        ]
    }

    #[inline]
    fn dim_rgb(c: Rgb) -> Rgb {
        Rgb::new(
            ((c.r as u16 * 2) / 3) as u8,
            ((c.g as u16 * 2) / 3) as u8,
            ((c.b as u16 * 2) / 3) as u8,
        )
    }

    fn push_rect(
        list: &mut Vec<QuadInstance>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        solid_uv: (f32, f32),
        color: Rgb,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        list.push(QuadInstance {
            pos: [x, y],
            size: [w, h],
            uv_pos: [solid_uv.0, solid_uv.1],
            uv_size: [0.0, 0.0],
            color: Self::rgb_to_f32(color),
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_rect_premul(
        list: &mut Vec<QuadInstance>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        solid_uv: (f32, f32),
        color: Rgb,
        alpha: f32,
    ) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        list.push(QuadInstance {
            pos: [x, y],
            size: [w, h],
            uv_pos: [solid_uv.0, solid_uv.1],
            uv_size: [0.0, 0.0],
            color: [
                color.r as f32 / 255.0 * a,
                color.g as f32 / 255.0 * a,
                color.b as f32 / 255.0 * a,
                a,
            ],
        });
    }

    fn upload_atlas_patch(&mut self, up: crate::renderer::atlas::PendingUpload) {
        unsafe {
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            self.gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                up.x as i32,
                up.y as i32,
                up.width as i32,
                up.height as i32,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&up.rgba_pixels)),
            );
        }
    }

    fn pack_and_upload_glyph(
        &mut self,
        ch: char,
        bold: bool,
        italic: bool,
    ) -> crate::renderer::atlas::AtlasEntry {
        let (entry, upload) = self.atlas.get_or_pack(&mut self.font, ch, bold, italic);
        if self.atlas.needs_full_clear {
            self.clear_atlas_texture();
        }
        if let Some(up) = upload {
            self.upload_atlas_patch(up);
        }
        entry
    }

    fn pack_and_upload_curly(
        &mut self,
        width: u32,
        height: u32,
    ) -> crate::renderer::atlas::AtlasEntry {
        let (entry, upload) = self.atlas.get_or_pack_curly(width, height);
        if self.atlas.needs_full_clear {
            self.clear_atlas_texture();
        }
        if let Some(up) = upload {
            self.upload_atlas_patch(up);
        }
        entry
    }

    fn pack_and_upload_str(
        &mut self,
        text: &str,
        bold: bool,
        italic: bool,
    ) -> crate::renderer::atlas::AtlasEntry {
        let (entry, upload) = self
            .atlas
            .get_or_pack_str(&mut self.font, text, bold, italic);
        if self.atlas.needs_full_clear {
            self.clear_atlas_texture();
        }
        if let Some(up) = upload {
            self.upload_atlas_patch(up);
        }
        entry
    }

    fn get_or_upload_image_texture(
        &mut self,
        image_id: u32,
        pixel_w: u32,
        pixel_h: u32,
        rgba: &Arc<Vec<u8>>,
    ) -> Option<glow::Texture> {
        let key = (image_id, Arc::as_ptr(rgba) as usize);
        if let Some(&tex) = self.image_textures.get(&key) {
            return Some(tex);
        }
        unsafe {
            let tex = self.gl.create_texture().ok()?;
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            self.gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            self.gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                pixel_w as i32,
                pixel_h as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(rgba.as_slice())),
            );
            self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
            self.image_textures.insert(key, tex);
            Some(tex)
        }
    }

    fn push_overlay_text(
        &mut self,
        x_start: u32,
        y_top: u32,
        max_x: u32,
        text: &str,
        fg: Rgb,
        bold: bool,
    ) {
        let (cell_w, _) = self.font.cell_size();
        let baseline = self.font.baseline();
        let color = Self::rgb_to_f32(fg);
        let mut cx = x_start;

        for ch in text.chars() {
            if cx + cell_w > max_x {
                break;
            }
            if ch != ' ' {
                let entry = self.pack_and_upload_glyph(ch, bold, false);
                if entry.width > 0 && entry.height > 0 {
                    let gx0 = cx as i32 + entry.left;
                    let gy0 = y_top as i32 + baseline - entry.top;
                    let tint = if entry.is_color {
                        [1.0, 1.0, 1.0, 1.0]
                    } else {
                        color
                    };
                    self.overlay_instances.push(QuadInstance {
                        pos: [gx0 as f32, gy0 as f32],
                        size: [entry.width as f32, entry.height as f32],
                        uv_pos: [entry.u0, entry.v0],
                        uv_size: [entry.du, entry.dv],
                        color: tint,
                    });
                }
            }
            cx += cell_w;
        }
    }

    fn enqueue_pane(&mut self, pane: &PaneRenderView<'_>, default_bg: Rgb, solid_uv: (f32, f32)) {
        let term = pane.terminal;
        let rect = pane.rect;
        let (cell_w, cell_h) = self.font.cell_size();
        let baseline = self.font.baseline();
        let clip_right = (rect.x + rect.w).min(self.width);
        let clip_bottom = (rect.y + rect.h).min(self.height);

        let cursor = term.cursor();
        let show_cursor = cursor.visible && term.scroll_offset() == 0;

        for row in 0..term.rows() {
            let cell_y = rect.y + self.padding_y + (row as u32) * cell_h;
            if cell_y >= clip_bottom {
                break;
            }

            if pane.show_prompt_markers {
                if let Some(status) = term.prompt_marker_at_visible_row(row) {
                    let marker_color = match status {
                        PromptStatus::Success => term.palette.ansi[2],
                        PromptStatus::Failed => term.palette.ansi[1],
                        PromptStatus::Running => term.palette.cursor,
                    };
                    let mh = cell_h
                        .saturating_sub(4)
                        .max(2)
                        .min(clip_bottom.saturating_sub(cell_y));
                    Self::push_rect(
                        &mut self.fg_instances,
                        (rect.x + 1) as f32,
                        (cell_y + 2).min(clip_bottom.saturating_sub(mh)) as f32,
                        3.0,
                        mh as f32,
                        solid_uv,
                        marker_color,
                    );
                }
            }

            let mut skip_ligature_until = 0usize;
            for col in 0..term.cols() {
                let cell_x = rect.x + self.padding_x + (col as u32) * cell_w;
                if cell_x >= clip_right {
                    break;
                }

                let cell = term.visible_cell(row, col);
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }

                let is_wide = cell.flags.contains(CellFlags::WIDE_CHAR);
                let draw_w = (if is_wide { cell_w * 2 } else { cell_w })
                    .min(clip_right.saturating_sub(cell_x));
                let draw_h = cell_h.min(clip_bottom.saturating_sub(cell_y));

                let mut fg_rgb = term.palette.resolve(cell.fg);
                let mut bg_rgb = term.palette.resolve(cell.bg);

                if cell.flags.contains(CellFlags::BOLD) {
                    if let Color::Indexed(idx) = cell.fg {
                        if idx < 8 {
                            fg_rgb = term.palette.ansi[(idx + 8) as usize];
                        }
                    }
                }
                if cell.flags.contains(CellFlags::DIM) {
                    fg_rgb = Self::dim_rgb(fg_rgb);
                }
                if cell.flags.contains(CellFlags::INVERSE) {
                    std::mem::swap(&mut fg_rgb, &mut bg_rgb);
                }

                let is_selected = term.is_visible_cell_selected(row, col);
                let search_hit =
                    match_highlight_at(term, row, col, pane.search_matches, pane.current_match);
                let is_cursor = show_cursor && row == cursor.row && col == cursor.col;
                let cursor_active = pane.focused && pane.window_focused;
                let block_cursor_active = is_cursor
                    && cursor_active
                    && pane.cursor_visible_phase
                    && cursor.shape == CursorShape::Block;

                if block_cursor_active {
                    bg_rgb = term.palette.cursor;
                    fg_rgb = term.palette.default_bg;
                } else if let Some(is_current) = search_hit {
                    if is_current {
                        bg_rgb = SEARCH_CURRENT_BG;
                        fg_rgb = SEARCH_CURRENT_FG;
                    } else {
                        bg_rgb = SEARCH_MATCH_BG;
                    }
                } else if is_selected {
                    bg_rgb = term.palette.selection_bg;
                    fg_rgb = term.palette.selection_fg;
                }

                if bg_rgb != default_bg
                    || block_cursor_active
                    || is_selected
                    || search_hit.is_some()
                {
                    Self::push_rect(
                        &mut self.bg_instances,
                        cell_x as f32,
                        cell_y as f32,
                        draw_w as f32,
                        draw_h as f32,
                        solid_uv,
                        bg_rgb,
                    );
                }

                let fg_color = Self::rgb_to_f32(fg_rgb);

                if col >= skip_ligature_until
                    && cell.ch != ' '
                    && !cell.flags.contains(CellFlags::HIDDEN)
                {
                    let bold = cell.flags.contains(CellFlags::BOLD);
                    let italic = cell.flags.contains(CellFlags::ITALIC);
                    let entry = if cell.extra_id > 0 {
                        if let Some(cluster) = term.cell_grapheme(cell.extra_id) {
                            self.pack_and_upload_str(cluster, bold, italic)
                        } else {
                            self.pack_and_upload_glyph(cell.ch, bold, italic)
                        }
                    } else if pane.ligatures_enabled
                        && is_ligature_char(cell.ch)
                        && !is_cursor
                        && !is_selected
                        && search_hit.is_none()
                    {
                        let mut run = String::with_capacity(4);
                        run.push(cell.ch);
                        let mut next_col = col + 1;
                        while next_col < term.cols() && run.len() < 4 {
                            let nc = term.visible_cell(row, next_col);
                            if nc.extra_id == 0
                                && is_ligature_char(nc.ch)
                                && nc.fg == cell.fg
                                && nc.bg == cell.bg
                                && nc.flags == cell.flags
                                && nc.link_id == cell.link_id
                                && !(show_cursor && row == cursor.row && next_col == cursor.col)
                                && !term.is_visible_cell_selected(row, next_col)
                                && match_highlight_at(
                                    term,
                                    row,
                                    next_col,
                                    pane.search_matches,
                                    pane.current_match,
                                )
                                .is_none()
                            {
                                run.push(nc.ch);
                                next_col += 1;
                            } else {
                                break;
                            }
                        }
                        if run.len() >= 2 {
                            skip_ligature_until = col + run.len();
                            self.pack_and_upload_str(&run, bold, italic)
                        } else {
                            self.pack_and_upload_glyph(cell.ch, bold, italic)
                        }
                    } else {
                        self.pack_and_upload_glyph(cell.ch, bold, italic)
                    };

                    if entry.width > 0 && entry.height > 0 {
                        let gx0 = cell_x as i32 + entry.left;
                        let gy0 = cell_y as i32 + baseline - entry.top;
                        let tint = if entry.is_color {
                            [1.0, 1.0, 1.0, 1.0]
                        } else {
                            fg_color
                        };
                        self.fg_instances.push(QuadInstance {
                            pos: [gx0 as f32, gy0 as f32],
                            size: [entry.width as f32, entry.height as f32],
                            uv_pos: [entry.u0, entry.v0],
                            uv_size: [entry.du, entry.dv],
                            color: tint,
                        });
                    }
                }

                let mut ul_style = cell.flags.underline_style();
                if ul_style == UnderlineStyle::None && cell.link_id != 0 {
                    ul_style = UnderlineStyle::Single;
                }
                if ul_style != UnderlineStyle::None {
                    let ul_color = cell
                        .underline_color
                        .map(|c| term.palette.resolve(c))
                        .unwrap_or(fg_rgb);
                    let ul_y = (cell_y as i32 + baseline + 2)
                        .clamp(rect.y as i32, clip_bottom as i32 - 1)
                        as u32;
                    match ul_style {
                        UnderlineStyle::None => {}
                        UnderlineStyle::Single => {
                            Self::push_rect(
                                &mut self.fg_instances,
                                cell_x as f32,
                                ul_y as f32,
                                draw_w as f32,
                                1.0,
                                solid_uv,
                                ul_color,
                            );
                        }
                        UnderlineStyle::Double => {
                            let y1 = ul_y.saturating_sub(1).max(cell_y);
                            let y2 = (ul_y + 1).min(clip_bottom.saturating_sub(1));
                            Self::push_rect(
                                &mut self.fg_instances,
                                cell_x as f32,
                                y1 as f32,
                                draw_w as f32,
                                1.0,
                                solid_uv,
                                ul_color,
                            );
                            Self::push_rect(
                                &mut self.fg_instances,
                                cell_x as f32,
                                y2 as f32,
                                draw_w as f32,
                                1.0,
                                solid_uv,
                                ul_color,
                            );
                        }
                        UnderlineStyle::Dotted => {
                            let mut x = cell_x;
                            let end_x = cell_x + draw_w;
                            while x < end_x {
                                if x.is_multiple_of(3) {
                                    let seg_w = 1u32.min(end_x - x);
                                    Self::push_rect(
                                        &mut self.fg_instances,
                                        x as f32,
                                        ul_y as f32,
                                        seg_w as f32,
                                        1.0,
                                        solid_uv,
                                        ul_color,
                                    );
                                }
                                x += 1;
                            }
                        }
                        UnderlineStyle::Dashed => {
                            let dash_w = (cell_w / 2).max(3).min(draw_w);
                            Self::push_rect(
                                &mut self.fg_instances,
                                cell_x as f32,
                                ul_y as f32,
                                dash_w as f32,
                                1.0,
                                solid_uv,
                                ul_color,
                            );
                            if is_wide && draw_w > cell_w {
                                let second_x = cell_x + cell_w;
                                let second_w =
                                    dash_w.min((cell_x + draw_w).saturating_sub(second_x));
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    second_x as f32,
                                    ul_y as f32,
                                    second_w as f32,
                                    1.0,
                                    solid_uv,
                                    ul_color,
                                );
                            }
                        }
                        UnderlineStyle::Curly => {
                            let wave_h = (cell_h / 5).clamp(3, 5);
                            let wave_y = ul_y
                                .saturating_sub(wave_h / 2)
                                .min(clip_bottom.saturating_sub(wave_h));
                            let entry = self.pack_and_upload_curly(cell_w, wave_h);
                            let tint = Self::rgb_to_f32(ul_color);
                            let w1 = cell_w.min(draw_w);
                            let u_scale1 = w1 as f32 / cell_w.max(1) as f32;
                            self.fg_instances.push(QuadInstance {
                                pos: [cell_x as f32, wave_y as f32],
                                size: [w1 as f32, wave_h as f32],
                                uv_pos: [entry.u0, entry.v0],
                                uv_size: [entry.du * u_scale1, entry.dv],
                                color: tint,
                            });
                            if is_wide && draw_w > cell_w {
                                let x2 = cell_x + cell_w;
                                let w2 = (cell_x + draw_w).saturating_sub(x2).min(cell_w);
                                let u_scale2 = w2 as f32 / cell_w.max(1) as f32;
                                self.fg_instances.push(QuadInstance {
                                    pos: [x2 as f32, wave_y as f32],
                                    size: [w2 as f32, wave_h as f32],
                                    uv_pos: [entry.u0, entry.v0],
                                    uv_size: [entry.du * u_scale2, entry.dv],
                                    color: tint,
                                });
                            }
                        }
                    }
                }

                if cell.flags.contains(CellFlags::STRIKETHROUGH) {
                    let st_y = (cell_y + cell_h / 2).min(clip_bottom.saturating_sub(1));
                    Self::push_rect(
                        &mut self.fg_instances,
                        cell_x as f32,
                        st_y as f32,
                        draw_w as f32,
                        1.0,
                        solid_uv,
                        fg_rgb,
                    );
                }

                // Foreground cursor geometry (Bar / Underline when active; outline/dimmed when unfocused)
                if is_cursor {
                    if cursor_active {
                        if pane.cursor_visible_phase {
                            let c = term.palette.cursor;
                            match cursor.shape {
                                CursorShape::Block => {}
                                CursorShape::Bar => {
                                    let bar_w = (cell_w / 6).clamp(2, 3).min(draw_w);
                                    Self::push_rect(
                                        &mut self.fg_instances,
                                        cell_x as f32,
                                        cell_y as f32,
                                        bar_w as f32,
                                        draw_h as f32,
                                        solid_uv,
                                        c,
                                    );
                                }
                                CursorShape::Underline => {
                                    let bar_h = (cell_h / 8).clamp(2, 3).min(draw_h);
                                    Self::push_rect(
                                        &mut self.fg_instances,
                                        cell_x as f32,
                                        (cell_y + draw_h.saturating_sub(bar_h)) as f32,
                                        draw_w as f32,
                                        bar_h as f32,
                                        solid_uv,
                                        c,
                                    );
                                }
                            }
                        }
                    } else {
                        let c = term.palette.cursor;
                        match cursor.shape {
                            CursorShape::Block => {
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    cell_x as f32,
                                    cell_y as f32,
                                    draw_w as f32,
                                    1.0,
                                    solid_uv,
                                    c,
                                );
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    cell_x as f32,
                                    (cell_y + draw_h.saturating_sub(1)) as f32,
                                    draw_w as f32,
                                    1.0,
                                    solid_uv,
                                    c,
                                );
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    cell_x as f32,
                                    cell_y as f32,
                                    1.0,
                                    draw_h as f32,
                                    solid_uv,
                                    c,
                                );
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    (cell_x + draw_w.saturating_sub(1)) as f32,
                                    cell_y as f32,
                                    1.0,
                                    draw_h as f32,
                                    solid_uv,
                                    c,
                                );
                            }
                            CursorShape::Bar => {
                                let muted = mix_rgb(term.palette.default_bg, c, 0.55);
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    cell_x as f32,
                                    cell_y as f32,
                                    1.0,
                                    draw_h as f32,
                                    solid_uv,
                                    muted,
                                );
                            }
                            CursorShape::Underline => {
                                let muted = mix_rgb(term.palette.default_bg, c, 0.55);
                                Self::push_rect(
                                    &mut self.fg_instances,
                                    cell_x as f32,
                                    (cell_y + draw_h.saturating_sub(1)) as f32,
                                    draw_w as f32,
                                    1.0,
                                    solid_uv,
                                    muted,
                                );
                            }
                        }
                    }
                }
            }
        }

        // Kitty Graphics Protocol inline images
        if !term.modes.alternate_screen {
            let vis_start = term.scrollback_len().saturating_sub(term.scroll_offset());
            let vis_end = vis_start + term.rows();
            for p in term.image_placements() {
                if p.abs_row + p.rows <= vis_start || p.abs_row >= vis_end {
                    continue;
                }
                let Some(tex) =
                    self.get_or_upload_image_texture(p.image_id, p.pixel_w, p.pixel_h, &p.rgba)
                else {
                    continue;
                };
                let full_x = rect.x + self.padding_x + (p.col as u32) * cell_w;
                let full_w = (p.cols as u32) * cell_w;
                let full_h = (p.rows as u32) * cell_h;
                let row_delta = p.abs_row as i64 - vis_start as i64;
                let full_y = (rect.y + self.padding_y) as i64 + row_delta * cell_h as i64;

                let draw_x0 = full_x.max(rect.x);
                let draw_x1 = (full_x + full_w).min(clip_right);
                let draw_y0 = full_y.max(rect.y as i64) as u32;
                let draw_y1 = (full_y + full_h as i64).min(clip_bottom as i64).max(0) as u32;
                if draw_x1 <= draw_x0 || draw_y1 <= draw_y0 {
                    continue;
                }

                let u0 = (draw_x0 - full_x) as f32 / full_w.max(1) as f32;
                let du = (draw_x1 - draw_x0) as f32 / full_w.max(1) as f32;
                let v0 = (draw_y0 as i64 - full_y) as f32 / full_h.max(1) as f32;
                let dv = (draw_y1 - draw_y0) as f32 / full_h.max(1) as f32;

                self.pending_images.push((
                    tex,
                    QuadInstance {
                        pos: [draw_x0 as f32, draw_y0 as f32],
                        size: [(draw_x1 - draw_x0) as f32, (draw_y1 - draw_y0) as f32],
                        uv_pos: [u0, v0],
                        uv_size: [du, dv],
                        color: [1.0, 1.0, 1.0, 1.0],
                    },
                ));
            }
        }

        // Inline IME preedit composition overlay anchored at the active cursor
        if pane.focused && pane.window_focused && term.scroll_offset() == 0 {
            if let Some(preedit) = pane.ime_preedit.filter(|s| !s.is_empty()) {
                let cx0 = rect.x + self.padding_x + (cursor.col as u32) * cell_w;
                let cy0 = rect.y + self.padding_y + (cursor.row as u32) * cell_h;
                if cx0 < clip_right && cy0 < clip_bottom {
                    let cols_needed: u32 = preedit
                        .chars()
                        .map(|ch| {
                            unicode_width::UnicodeWidthChar::width(ch)
                                .unwrap_or(1)
                                .max(1) as u32
                        })
                        .sum();
                    let box_w = (cols_needed * cell_w).min(clip_right.saturating_sub(cx0));
                    let box_h = cell_h.min(clip_bottom.saturating_sub(cy0));
                    let pre_bg = mix_rgb(term.palette.default_bg, term.palette.cursor, 0.24);
                    Self::push_rect(
                        &mut self.fg_instances,
                        cx0 as f32,
                        cy0 as f32,
                        box_w as f32,
                        box_h as f32,
                        solid_uv,
                        pre_bg,
                    );
                    Self::push_rect(
                        &mut self.fg_instances,
                        cx0 as f32,
                        (cy0 + box_h.saturating_sub(2)) as f32,
                        box_w as f32,
                        2.0_f32.min(box_h as f32),
                        solid_uv,
                        term.palette.cursor,
                    );
                    let pre_fg = Self::rgb_to_f32(term.palette.default_fg);
                    let mut x = cx0;
                    for ch in preedit.chars() {
                        let cw = unicode_width::UnicodeWidthChar::width(ch)
                            .unwrap_or(1)
                            .max(1) as u32
                            * cell_w;
                        if x + cell_w > clip_right {
                            break;
                        }
                        if ch != ' ' {
                            let entry = self.pack_and_upload_glyph(ch, false, false);
                            if entry.width > 0 && entry.height > 0 {
                                let gx0 = x as i32 + entry.left;
                                let gy0 = cy0 as i32 + baseline - entry.top;
                                let tint = if entry.is_color {
                                    [1.0, 1.0, 1.0, 1.0]
                                } else {
                                    pre_fg
                                };
                                self.fg_instances.push(QuadInstance {
                                    pos: [gx0 as f32, gy0 as f32],
                                    size: [entry.width as f32, entry.height as f32],
                                    uv_pos: [entry.u0, entry.v0],
                                    uv_size: [entry.du, entry.dv],
                                    color: tint,
                                });
                            }
                        }
                        x += cw;
                    }
                }
            }
        }

        let sb_len = term.scrollback_len();
        if sb_len > 0 && term.scroll_offset() > 0 && rect.w > 6 && rect.h > 20 {
            let total_lines = sb_len + term.rows();
            let bar_h = ((term.rows() as f32 / total_lines as f32) * rect.h as f32)
                .clamp(24.0, rect.h as f32);
            let scroll_ratio = 1.0 - (term.scroll_offset() as f32 / sb_len as f32);
            let bar_y = rect.y as f32 + (rect.h as f32 - bar_h) * scroll_ratio;
            Self::push_rect(
                &mut self.fg_instances,
                clip_right.saturating_sub(5) as f32,
                bar_y,
                3.0,
                bar_h,
                solid_uv,
                term.palette.cursor,
            );
        }
    }

    fn enqueue_tab_bar(
        &mut self,
        tabs: &[TabBarItem<'_>],
        y_offset: u32,
        bar_h: u32,
        palette: &Palette,
        solid_uv: (f32, f32),
        bar_alpha: f32,
    ) {
        if tabs.len() <= 1 || bar_h == 0 {
            return;
        }
        let fb_w = self.width;
        let bar_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.06);
        let active_bg = mix_rgb(palette.default_bg, palette.cursor, 0.22);
        let divider_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);

        Self::push_rect_premul(
            &mut self.chrome_bg_instances,
            0.0,
            y_offset as f32,
            fb_w as f32,
            bar_h as f32,
            solid_uv,
            bar_bg,
            bar_alpha,
        );
        if bar_alpha > 0.0 {
            Self::push_rect_premul(
                &mut self.chrome_bg_instances,
                0.0,
                (y_offset + bar_h.saturating_sub(1)) as f32,
                fb_w as f32,
                1.0,
                solid_uv,
                divider_bg,
                bar_alpha,
            );
        }

        let tab_w = (fb_w / tabs.len() as u32).max(1);
        let (_, cell_h) = self.font.cell_size();
        let text_y = y_offset + bar_h.saturating_sub(cell_h) / 2;

        for (i, tab) in tabs.iter().enumerate() {
            let x0 = i as u32 * tab_w;
            let w = if i + 1 == tabs.len() {
                fb_w.saturating_sub(x0)
            } else {
                tab_w
            };
            if tab.active {
                let active_alpha = if bar_alpha > 0.0 {
                    (bar_alpha + 0.08).min(1.0)
                } else {
                    0.0
                };
                Self::push_rect_premul(
                    &mut self.chrome_bg_instances,
                    x0 as f32,
                    y_offset as f32,
                    w as f32,
                    bar_h.saturating_sub(1) as f32,
                    solid_uv,
                    active_bg,
                    active_alpha,
                );
                Self::push_rect(
                    &mut self.overlay_instances,
                    x0 as f32,
                    (y_offset + bar_h.saturating_sub(2)) as f32,
                    w as f32,
                    2.0,
                    solid_uv,
                    palette.cursor,
                );
            }
            if i > 0 && bar_alpha > 0.0 {
                Self::push_rect_premul(
                    &mut self.chrome_bg_instances,
                    x0 as f32,
                    (y_offset + 3) as f32,
                    1.0,
                    bar_h.saturating_sub(6) as f32,
                    solid_uv,
                    divider_bg,
                    bar_alpha,
                );
            }

            let label = format!(" {}: {} ", i + 1, tab.title);
            let fg = if tab.active {
                palette.default_fg
            } else {
                Self::dim_rgb(palette.default_fg)
            };
            let mut text_x = x0 + 6;
            if !tab.active && tab.has_activity && w > 18 {
                let dot_y = y_offset + bar_h.saturating_sub(6) / 2;
                Self::push_rect(
                    &mut self.overlay_instances,
                    (x0 + 6) as f32,
                    dot_y as f32,
                    5.0,
                    5.0,
                    solid_uv,
                    palette.cursor,
                );
                text_x = x0 + 13;
            }
            self.push_overlay_text(
                text_x,
                text_y,
                x0 + w.saturating_sub(6),
                &label,
                fg,
                tab.active,
            );
        }
    }

    fn enqueue_menu(
        &mut self,
        menu: &MenuRenderData,
        palette: &Palette,
        solid_uv: (f32, f32),
        bar_alpha: f32,
    ) {
        let fb_w = self.width;
        let (cell_w, cell_h) = self.font.cell_size();
        let bar_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.04);
        let hover_bg = mix_rgb(palette.default_bg, palette.cursor, 0.28);
        let border_col = mix_rgb(palette.default_bg, palette.default_fg, 0.22);

        if menu.bar_height > 0 {
            Self::push_rect_premul(
                &mut self.chrome_bg_instances,
                0.0,
                0.0,
                fb_w as f32,
                menu.bar_height as f32,
                solid_uv,
                bar_bg,
                bar_alpha,
            );
            if bar_alpha > 0.0 {
                Self::push_rect_premul(
                    &mut self.chrome_bg_instances,
                    0.0,
                    menu.bar_height.saturating_sub(1) as f32,
                    fb_w as f32,
                    1.0,
                    solid_uv,
                    border_col,
                    bar_alpha,
                );
            }

            let text_y = menu.bar_height.saturating_sub(cell_h) / 2;
            for btn in &menu.bar_buttons {
                if btn.open || btn.hovered {
                    Self::push_rect(
                        &mut self.overlay_instances,
                        btn.rect.x as f32,
                        btn.rect.y as f32,
                        btn.rect.w as f32,
                        btn.rect.h as f32,
                        solid_uv,
                        hover_bg,
                    );
                }
                self.push_overlay_text(
                    btn.rect.x + 9,
                    text_y,
                    btn.rect.x + btn.rect.w,
                    btn.title,
                    palette.default_fg,
                    btn.open,
                );
            }

            if menu.ipc_enabled {
                let badge = "IPC/MCP ON";
                let bw = badge.len() as u32 * cell_w + 12;
                let bx = fb_w.saturating_sub(bw + 6);
                Self::push_rect(
                    &mut self.overlay_instances,
                    bx as f32,
                    3.0,
                    bw as f32,
                    menu.bar_height.saturating_sub(6) as f32,
                    solid_uv,
                    mix_rgb(palette.default_bg, palette.cursor, 0.20),
                );
                self.push_overlay_text(bx + 6, text_y, bx + bw, badge, palette.cursor, true);
            }
        }

        if let Some(ref popup) = menu.popup {
            let r = popup.rect;
            let shadow = mix_rgb(palette.default_bg, Rgb::new(0, 0, 0), 0.65);
            let popup_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.08);
            let sep_col = mix_rgb(palette.default_bg, palette.default_fg, 0.20);
            let dim_fg = Self::dim_rgb(palette.default_fg);

            Self::push_rect(
                &mut self.overlay_instances,
                (r.x + 3) as f32,
                (r.y + 3) as f32,
                r.w as f32,
                r.h as f32,
                solid_uv,
                shadow,
            );
            Self::push_rect(
                &mut self.overlay_instances,
                r.x as f32,
                r.y as f32,
                r.w as f32,
                r.h as f32,
                solid_uv,
                popup_bg,
            );
            Self::push_rect(
                &mut self.overlay_instances,
                r.x as f32,
                r.y as f32,
                r.w as f32,
                1.0,
                solid_uv,
                border_col,
            );
            Self::push_rect(
                &mut self.overlay_instances,
                r.x as f32,
                (r.y + r.h.saturating_sub(1)) as f32,
                r.w as f32,
                1.0,
                solid_uv,
                border_col,
            );
            Self::push_rect(
                &mut self.overlay_instances,
                r.x as f32,
                r.y as f32,
                1.0,
                r.h as f32,
                solid_uv,
                border_col,
            );
            Self::push_rect(
                &mut self.overlay_instances,
                (r.x + r.w.saturating_sub(1)) as f32,
                r.y as f32,
                1.0,
                r.h as f32,
                solid_uv,
                border_col,
            );

            for row in &popup.rows {
                match row.entry {
                    MenuEntry::Separator => {
                        let sy = row.rect.y + row.rect.h / 2;
                        Self::push_rect(
                            &mut self.overlay_instances,
                            (row.rect.x + 6) as f32,
                            sy as f32,
                            row.rect.w.saturating_sub(12) as f32,
                            1.0,
                            solid_uv,
                            sep_col,
                        );
                    }
                    MenuEntry::Item {
                        label, shortcut, ..
                    } => {
                        if row.hovered {
                            Self::push_rect(
                                &mut self.overlay_instances,
                                row.rect.x as f32,
                                row.rect.y as f32,
                                row.rect.w as f32,
                                row.rect.h as f32,
                                solid_uv,
                                hover_bg,
                            );
                        }
                        let ty = row.rect.y + row.rect.h.saturating_sub(cell_h) / 2;
                        self.push_overlay_text(
                            row.rect.x + 9,
                            ty,
                            row.rect.x + row.rect.w.saturating_sub(8),
                            label,
                            palette.default_fg,
                            row.hovered,
                        );
                        if !shortcut.is_empty() {
                            let sw = shortcut.chars().count() as u32 * cell_w;
                            let sx = (row.rect.x + row.rect.w).saturating_sub(sw + 9);
                            self.push_overlay_text(
                                sx,
                                ty,
                                row.rect.x + row.rect.w.saturating_sub(4),
                                shortcut,
                                if row.hovered {
                                    palette.default_fg
                                } else {
                                    dim_fg
                                },
                                false,
                            );
                        }
                    }
                }
            }
        }
    }

    fn enqueue_preferences(
        &mut self,
        prefs: &PreferencesRenderData,
        palette: &Palette,
        solid_uv: (f32, f32),
    ) {
        let (cell_w, cell_h) = self.font.cell_size();
        let r = prefs.rect;
        let shadow = mix_rgb(palette.default_bg, Rgb::new(0, 0, 0), 0.70);
        let panel_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.07);
        let header_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.12);
        let row_sel_bg = mix_rgb(palette.default_bg, palette.cursor, 0.24);
        let row_hov_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.11);
        let btn_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.14);
        let border = palette.cursor;
        let hairline = mix_rgb(palette.default_bg, palette.default_fg, 0.20);

        Self::push_rect(
            &mut self.overlay_instances,
            (r.x + 5) as f32,
            (r.y + 5) as f32,
            r.w as f32,
            r.h as f32,
            solid_uv,
            shadow,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            r.h as f32,
            solid_uv,
            panel_bg,
        );

        let header_h = cell_h + 18;
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            header_h as f32,
            solid_uv,
            header_bg,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            (r.y + header_h) as f32,
            r.w as f32,
            1.0,
            solid_uv,
            hairline,
        );
        self.push_overlay_text(
            r.x + 14,
            r.y + header_h.saturating_sub(cell_h) / 2,
            r.x + r.w.saturating_sub(14),
            prefs.title,
            palette.default_fg,
            true,
        );

        for row in &prefs.rows {
            if row.selected {
                Self::push_rect(
                    &mut self.overlay_instances,
                    row.rect.x as f32,
                    row.rect.y as f32,
                    row.rect.w as f32,
                    row.rect.h as f32,
                    solid_uv,
                    row_sel_bg,
                );
            } else if row.hovered {
                Self::push_rect(
                    &mut self.overlay_instances,
                    row.rect.x as f32,
                    row.rect.y as f32,
                    row.rect.w as f32,
                    row.rect.h as f32,
                    solid_uv,
                    row_hov_bg,
                );
            }

            let ty = row.rect.y + row.rect.h.saturating_sub(cell_h) / 2;
            self.push_overlay_text(
                row.rect.x + 8,
                ty,
                row.left_btn.x.saturating_sub(6),
                row.label,
                palette.default_fg,
                row.selected,
            );

            Self::push_rect(
                &mut self.overlay_instances,
                row.left_btn.x as f32,
                row.left_btn.y as f32,
                row.left_btn.w as f32,
                row.left_btn.h as f32,
                solid_uv,
                btn_bg,
            );
            Self::push_rect(
                &mut self.overlay_instances,
                row.right_btn.x as f32,
                row.right_btn.y as f32,
                row.right_btn.w as f32,
                row.right_btn.h as f32,
                solid_uv,
                btn_bg,
            );
            self.push_overlay_text(
                row.left_btn.x + row.left_btn.w.saturating_sub(cell_w) / 2,
                ty,
                row.left_btn.x + row.left_btn.w,
                "<",
                palette.default_fg,
                true,
            );
            self.push_overlay_text(
                row.right_btn.x + row.right_btn.w.saturating_sub(cell_w) / 2,
                ty,
                row.right_btn.x + row.right_btn.w,
                ">",
                palette.default_fg,
                true,
            );

            let val_x0 = row.left_btn.x + row.left_btn.w + 6;
            let val_max = row.right_btn.x.saturating_sub(6);
            if row.editing {
                let box_x = row.left_btn.x + row.left_btn.w + 3;
                let box_w = row.right_btn.x.saturating_sub(box_x + 3);
                let box_y = row.rect.y + 2;
                let box_h = row.rect.h.saturating_sub(4);
                let edit_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);
                Self::push_rect(
                    &mut self.overlay_instances,
                    box_x as f32,
                    box_y as f32,
                    box_w as f32,
                    box_h as f32,
                    solid_uv,
                    edit_bg,
                );
                Self::push_rect(
                    &mut self.overlay_instances,
                    box_x as f32,
                    box_y as f32,
                    box_w as f32,
                    1.0,
                    solid_uv,
                    palette.cursor,
                );
                Self::push_rect(
                    &mut self.overlay_instances,
                    box_x as f32,
                    (box_y + box_h.saturating_sub(1)) as f32,
                    box_w as f32,
                    1.0,
                    solid_uv,
                    palette.cursor,
                );
                Self::push_rect(
                    &mut self.overlay_instances,
                    box_x as f32,
                    box_y as f32,
                    1.0,
                    box_h as f32,
                    solid_uv,
                    palette.cursor,
                );
                Self::push_rect(
                    &mut self.overlay_instances,
                    (box_x + box_w.saturating_sub(1)) as f32,
                    box_y as f32,
                    1.0,
                    box_h as f32,
                    solid_uv,
                    palette.cursor,
                );
                let display = format!("{}_", row.value);
                self.push_overlay_text(val_x0 + 2, ty, val_max, &display, palette.default_fg, true);
            } else {
                let val_w =
                    (row.value.chars().count() as u32 * cell_w).min(val_max.saturating_sub(val_x0));
                let val_cx = val_x0 + val_max.saturating_sub(val_x0 + val_w) / 2;
                self.push_overlay_text(
                    val_cx,
                    ty,
                    val_max,
                    &row.value,
                    palette.cursor,
                    row.selected,
                );
            }
        }

        if let Some(ref msg) = prefs.status_msg {
            let sy = prefs.save_btn.y + prefs.save_btn.h.saturating_sub(cell_h) / 2;
            self.push_overlay_text(
                r.x + 14,
                sy,
                prefs.mcp_btn.x.saturating_sub(10),
                msg,
                palette.ansi[2],
                false,
            );
        }

        let mcp_bg = if prefs.mcp_hovered {
            row_sel_bg
        } else {
            btn_bg
        };
        Self::push_rect(
            &mut self.overlay_instances,
            prefs.mcp_btn.x as f32,
            prefs.mcp_btn.y as f32,
            prefs.mcp_btn.w as f32,
            prefs.mcp_btn.h as f32,
            solid_uv,
            mcp_bg,
        );
        let mcp_label = prefs.mcp_label;
        let mlw = mcp_label.chars().count() as u32 * cell_w;
        self.push_overlay_text(
            prefs.mcp_btn.x + prefs.mcp_btn.w.saturating_sub(mlw) / 2,
            prefs.mcp_btn.y + prefs.mcp_btn.h.saturating_sub(cell_h) / 2,
            prefs.mcp_btn.x + prefs.mcp_btn.w,
            mcp_label,
            palette.default_fg,
            false,
        );

        let save_bg = if prefs.save_hovered {
            palette.cursor
        } else {
            mix_rgb(palette.default_bg, palette.cursor, 0.35)
        };
        let save_fg = if prefs.save_hovered {
            palette.default_bg
        } else {
            palette.default_fg
        };
        Self::push_rect(
            &mut self.overlay_instances,
            prefs.save_btn.x as f32,
            prefs.save_btn.y as f32,
            prefs.save_btn.w as f32,
            prefs.save_btn.h as f32,
            solid_uv,
            save_bg,
        );
        let save_label = prefs.save_label;
        let slw = save_label.chars().count() as u32 * cell_w;
        self.push_overlay_text(
            prefs.save_btn.x + prefs.save_btn.w.saturating_sub(slw) / 2,
            prefs.save_btn.y + prefs.save_btn.h.saturating_sub(cell_h) / 2,
            prefs.save_btn.x + prefs.save_btn.w,
            save_label,
            save_fg,
            true,
        );

        let close_bg = if prefs.close_hovered {
            row_sel_bg
        } else {
            btn_bg
        };
        Self::push_rect(
            &mut self.overlay_instances,
            prefs.close_btn.x as f32,
            prefs.close_btn.y as f32,
            prefs.close_btn.w as f32,
            prefs.close_btn.h as f32,
            solid_uv,
            close_bg,
        );
        let close_label = prefs.close_label;
        let clw = close_label.chars().count() as u32 * cell_w;
        self.push_overlay_text(
            prefs.close_btn.x + prefs.close_btn.w.saturating_sub(clw) / 2,
            prefs.close_btn.y + prefs.close_btn.h.saturating_sub(cell_h) / 2,
            prefs.close_btn.x + prefs.close_btn.w,
            close_label,
            palette.default_fg,
            false,
        );

        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            (r.y + r.h.saturating_sub(1)) as f32,
            r.w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            1.0,
            r.h as f32,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            (r.x + r.w.saturating_sub(1)) as f32,
            r.y as f32,
            1.0,
            r.h as f32,
            solid_uv,
            border,
        );
    }

    fn enqueue_search_overlay(
        &mut self,
        search: &SearchOverlay<'_>,
        palette: &Palette,
        solid_uv: (f32, f32),
    ) {
        let (_, cell_h) = self.font.cell_size();
        let bar_h = cell_h + 10;
        let bar_w = self.width.min(420);
        let x0 = self.width.saturating_sub(bar_w + 10);
        let y0 = self.height.saturating_sub(bar_h + 10);

        let bg = mix_rgb(palette.default_bg, palette.default_fg, 0.12);
        let border = palette.cursor;
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            y0 as f32,
            bar_w as f32,
            bar_h as f32,
            solid_uv,
            bg,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            y0 as f32,
            bar_w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            (y0 + bar_h - 1) as f32,
            bar_w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            y0 as f32,
            1.0,
            bar_h as f32,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            (x0 + bar_w - 1) as f32,
            y0 as f32,
            1.0,
            bar_h as f32,
            solid_uv,
            border,
        );

        let count_str = if search.total_matches == 0 {
            if search.query.is_empty() {
                String::new()
            } else {
                " [0/0]".to_string()
            }
        } else {
            format!(" [{}/{}]", search.current_match + 1, search.total_matches)
        };
        let text = format!("{}: {}_ {}", search.prompt, search.query, count_str);
        self.push_overlay_text(
            x0 + 8,
            y0 + 5,
            x0 + bar_w.saturating_sub(8),
            &text,
            palette.default_fg,
            false,
        );
    }

    fn enqueue_command_palette(
        &mut self,
        pal: &CommandPaletteRenderData,
        palette: &Palette,
        solid_uv: (f32, f32),
    ) {
        let (cell_w, cell_h) = self.font.cell_size();
        let panel_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.09);
        let input_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);
        let sel_bg = mix_rgb(palette.default_bg, palette.cursor, 0.34);
        let hov_bg = mix_rgb(palette.default_bg, palette.cursor, 0.18);
        let border = palette.cursor;
        let r = pal.rect;

        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            r.h as f32,
            solid_uv,
            panel_bg,
        );
        self.push_overlay_text(
            r.x + 12,
            r.y + 5,
            r.x + r.w.saturating_sub(12),
            pal.title,
            palette.cursor,
            true,
        );

        let ir = pal.input_rect;
        Self::push_rect(
            &mut self.overlay_instances,
            ir.x as f32,
            ir.y as f32,
            ir.w as f32,
            ir.h as f32,
            solid_uv,
            input_bg,
        );
        let prompt_line = format!("> {}_", pal.query);
        self.push_overlay_text(
            ir.x + 8,
            ir.y + ir.h.saturating_sub(cell_h) / 2,
            ir.x + ir.w.saturating_sub(8),
            &prompt_line,
            palette.default_fg,
            false,
        );

        for row in &pal.rows {
            if row.selected {
                Self::push_rect(
                    &mut self.overlay_instances,
                    row.rect.x as f32,
                    row.rect.y as f32,
                    row.rect.w as f32,
                    row.rect.h as f32,
                    solid_uv,
                    sel_bg,
                );
            } else if row.hovered {
                Self::push_rect(
                    &mut self.overlay_instances,
                    row.rect.x as f32,
                    row.rect.y as f32,
                    row.rect.w as f32,
                    row.rect.h as f32,
                    solid_uv,
                    hov_bg,
                );
            }
            let ty = row.rect.y + row.rect.h.saturating_sub(cell_h) / 2;
            let sc_w = row.shortcut.chars().count() as u32 * cell_w;
            let sc_x = row.rect.x + row.rect.w.saturating_sub(sc_w + 10);
            self.push_overlay_text(
                row.rect.x + 10,
                ty,
                sc_x.saturating_sub(8),
                &row.label,
                palette.default_fg,
                row.selected,
            );
            if !row.shortcut.is_empty() {
                self.push_overlay_text(
                    sc_x,
                    ty,
                    row.rect.x + row.rect.w.saturating_sub(6),
                    row.shortcut,
                    Self::dim_rgb(palette.default_fg),
                    false,
                );
            }
        }

        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            (r.y + r.h.saturating_sub(1)) as f32,
            r.w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            1.0,
            r.h as f32,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            (r.x + r.w.saturating_sub(1)) as f32,
            r.y as f32,
            1.0,
            r.h as f32,
            solid_uv,
            border,
        );
    }

    fn enqueue_confirm_dialog(
        &mut self,
        dlg: &ConfirmDialogRenderData,
        palette: &Palette,
        solid_uv: (f32, f32),
    ) {
        let (cell_w, cell_h) = self.font.cell_size();
        let panel_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.10);
        let btn_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);
        let border = palette.cursor;
        let r = dlg.rect;

        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            r.h as f32,
            solid_uv,
            panel_bg,
        );
        self.push_overlay_text(
            r.x + 14,
            r.y + 10,
            r.x + r.w.saturating_sub(14),
            dlg.title,
            palette.cursor,
            true,
        );

        let body_y = r.y + cell_h + 22;
        self.push_overlay_text(
            r.x + 14,
            body_y,
            r.x + r.w.saturating_sub(14),
            &dlg.body,
            palette.default_fg,
            false,
        );

        let allow_bg = if dlg.allow_hovered {
            palette.cursor
        } else {
            mix_rgb(palette.default_bg, palette.cursor, 0.35)
        };
        let allow_fg = if dlg.allow_hovered {
            palette.default_bg
        } else {
            palette.default_fg
        };
        Self::push_rect(
            &mut self.overlay_instances,
            dlg.allow_btn.x as f32,
            dlg.allow_btn.y as f32,
            dlg.allow_btn.w as f32,
            dlg.allow_btn.h as f32,
            solid_uv,
            allow_bg,
        );
        let aw = dlg.allow_label.chars().count() as u32 * cell_w;
        self.push_overlay_text(
            dlg.allow_btn.x + dlg.allow_btn.w.saturating_sub(aw) / 2,
            dlg.allow_btn.y + dlg.allow_btn.h.saturating_sub(cell_h) / 2,
            dlg.allow_btn.x + dlg.allow_btn.w,
            dlg.allow_label,
            allow_fg,
            true,
        );

        let deny_bg = if dlg.deny_hovered {
            mix_rgb(palette.default_bg, palette.ansi[1], 0.45)
        } else {
            btn_bg
        };
        Self::push_rect(
            &mut self.overlay_instances,
            dlg.deny_btn.x as f32,
            dlg.deny_btn.y as f32,
            dlg.deny_btn.w as f32,
            dlg.deny_btn.h as f32,
            solid_uv,
            deny_bg,
        );
        let dw = dlg.deny_label.chars().count() as u32 * cell_w;
        self.push_overlay_text(
            dlg.deny_btn.x + dlg.deny_btn.w.saturating_sub(dw) / 2,
            dlg.deny_btn.y + dlg.deny_btn.h.saturating_sub(cell_h) / 2,
            dlg.deny_btn.x + dlg.deny_btn.w,
            dlg.deny_label,
            palette.default_fg,
            false,
        );

        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            r.w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            (r.y + r.h.saturating_sub(1)) as f32,
            r.w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            r.x as f32,
            r.y as f32,
            1.0,
            r.h as f32,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            (r.x + r.w.saturating_sub(1)) as f32,
            r.y as f32,
            1.0,
            r.h as f32,
            solid_uv,
            border,
        );
    }

    fn enqueue_rename_tab(
        &mut self,
        rename: &RenameTabRenderData<'_>,
        palette: &Palette,
        solid_uv: (f32, f32),
    ) {
        let (_, cell_h) = self.font.cell_size();
        let bar_h = cell_h + 14;
        let bar_w = self.width.min(440);
        let x0 = self.width.saturating_sub(bar_w) / 2;
        let y0 = 42.min(self.height.saturating_sub(bar_h));

        let bg = mix_rgb(palette.default_bg, palette.default_fg, 0.12);
        let border = palette.cursor;
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            y0 as f32,
            bar_w as f32,
            bar_h as f32,
            solid_uv,
            bg,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            y0 as f32,
            bar_w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            (y0 + bar_h - 1) as f32,
            bar_w as f32,
            1.0,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            x0 as f32,
            y0 as f32,
            1.0,
            bar_h as f32,
            solid_uv,
            border,
        );
        Self::push_rect(
            &mut self.overlay_instances,
            (x0 + bar_w - 1) as f32,
            y0 as f32,
            1.0,
            bar_h as f32,
            solid_uv,
            border,
        );

        let text = format!("{}: {}_", rename.prompt, rename.value);
        self.push_overlay_text(
            x0 + 10,
            y0 + bar_h.saturating_sub(cell_h) / 2,
            x0 + bar_w.saturating_sub(10),
            &text,
            palette.default_fg,
            false,
        );
    }
}

impl Renderer for GpuRenderer {
    fn backend_name(&self) -> &str {
        &self.backend_label
    }

    fn cell_size(&self) -> (u32, u32) {
        self.font.cell_size()
    }

    fn padding(&self) -> (u32, u32) {
        (self.padding_x, self.padding_y)
    }

    fn set_padding(&mut self, padding_x: u32, padding_y: u32) {
        self.padding_x = padding_x;
        self.padding_y = padding_y;
    }

    fn font_size(&self) -> f32 {
        self.font.font_size()
    }

    fn set_font_size(&mut self, size: f32) {
        if self.font.set_font_size(size) {
            self.atlas.reset();
        }
    }

    fn set_scale_factor(&mut self, scale_factor: f32) {
        if self.font.set_scale_factor(scale_factor) {
            self.atlas.reset();
        }
    }

    fn set_font_family(&mut self, family: Option<&str>) {
        self.font.set_font_family(family);
        self.atlas.reset();
    }

    fn list_monospace_families(&self) -> Vec<String> {
        self.font.list_monospace_families()
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        self.width = w;
        self.height = h;
        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(w).unwrap(),
            NonZeroU32::new(h).unwrap(),
        );
        unsafe {
            self.gl.viewport(0, 0, w as i32, h as i32);
        }
        Ok(())
    }

    fn render(&mut self, frame: &RenderFrame<'_>) -> Result<(), String> {
        if self.atlas.needs_full_clear {
            self.clear_atlas_texture();
        }

        let fb_w = self.width as f32;
        let fb_h = self.height as f32;
        let solid_uv = self.atlas.solid_uv();
        let default_bg = frame.palette.default_bg;

        self.bg_instances.clear();
        self.fg_instances.clear();
        self.chrome_bg_instances.clear();
        self.overlay_instances.clear();
        self.pending_images.clear();

        let mut active_img_keys: HashSet<(u32, usize)> = HashSet::new();
        for pane in frame.panes {
            for p in pane.terminal.image_placements() {
                active_img_keys.insert((p.image_id, Arc::as_ptr(&p.rgba) as usize));
            }
            self.enqueue_pane(pane, default_bg, solid_uv);
        }

        // Prune GPU textures for images that were deleted or evicted from scrollback
        let stale: Vec<(u32, usize)> = self
            .image_textures
            .keys()
            .copied()
            .filter(|k| !active_img_keys.contains(k))
            .collect();
        for key in stale {
            if let Some(tex) = self.image_textures.remove(&key) {
                unsafe {
                    self.gl.delete_texture(tex);
                }
            }
        }

        let divider_color = mix_rgb(frame.palette.default_bg, frame.palette.default_fg, 0.22);
        for div in frame.dividers {
            Self::push_rect(
                &mut self.overlay_instances,
                div.x as f32,
                div.y as f32,
                div.w as f32,
                div.h as f32,
                solid_uv,
                divider_color,
            );
        }

        if let Some(focused) = frame.panes.iter().find(|p| p.focused) {
            if frame.panes.len() > 1 || focused.zoomed {
                Self::push_rect(
                    &mut self.overlay_instances,
                    focused.rect.x as f32,
                    focused.rect.y as f32,
                    focused.rect.w as f32,
                    2.0,
                    solid_uv,
                    frame.palette.cursor,
                );
            }
        }

        let alpha = if frame.opacity.is_finite() {
            frame.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bar_alpha = if frame.transparent_chrome { alpha } else { 1.0 };

        self.enqueue_tab_bar(
            frame.tabs,
            frame.tab_bar_y,
            frame.tab_bar_height,
            frame.palette,
            solid_uv,
            bar_alpha,
        );

        if let Some(ref search) = frame.search {
            self.enqueue_search_overlay(search, frame.palette, solid_uv);
        }

        if let Some(menu) = frame.menu {
            self.enqueue_menu(menu, frame.palette, solid_uv, bar_alpha);
        }

        if let Some(prefs) = frame.preferences {
            self.enqueue_preferences(prefs, frame.palette, solid_uv);
        }

        if let Some(pal) = frame.command_palette {
            self.enqueue_command_palette(pal, frame.palette, solid_uv);
        }

        if let Some(ref rename) = frame.rename_tab {
            self.enqueue_rename_tab(rename, frame.palette, solid_uv);
        }

        if let Some(dlg) = frame.confirm_dialog {
            self.enqueue_confirm_dialog(dlg, frame.palette, solid_uv);
        }

        // Combine backgrounds + glyphs/decorations; draw inline images & translucent chrome bars before overlays
        self.bg_instances.extend_from_slice(&self.fg_instances);

        unsafe {
            self.gl.clear_color(
                default_bg.r as f32 / 255.0 * alpha,
                default_bg.g as f32 / 255.0 * alpha,
                default_bg.b as f32 / 255.0 * alpha,
                alpha,
            );
            self.gl.clear(glow::COLOR_BUFFER_BIT);

            self.gl.use_program(Some(self.program));
            self.gl.uniform_2_f32(self.u_viewport.as_ref(), fb_w, fb_h);
            self.gl.active_texture(glow::TEXTURE0);
            self.gl.bind_vertex_array(Some(self.vao));
            self.gl
                .bind_buffer(glow::ARRAY_BUFFER, Some(self.instance_vbo));

            if self.pending_images.is_empty() && self.chrome_bg_instances.is_empty() {
                self.bg_instances.extend_from_slice(&self.overlay_instances);
                if !self.bg_instances.is_empty() {
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
                    let byte_len = self.bg_instances.len() * std::mem::size_of::<QuadInstance>();
                    let raw_bytes = std::slice::from_raw_parts(
                        self.bg_instances.as_ptr() as *const u8,
                        byte_len,
                    );
                    self.gl
                        .buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STREAM_DRAW);
                    self.gl.draw_arrays_instanced(
                        glow::TRIANGLES,
                        0,
                        6,
                        self.bg_instances.len() as i32,
                    );
                }
            } else {
                if !self.bg_instances.is_empty() {
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
                    let byte_len = self.bg_instances.len() * std::mem::size_of::<QuadInstance>();
                    let raw_bytes = std::slice::from_raw_parts(
                        self.bg_instances.as_ptr() as *const u8,
                        byte_len,
                    );
                    self.gl
                        .buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STREAM_DRAW);
                    self.gl.draw_arrays_instanced(
                        glow::TRIANGLES,
                        0,
                        6,
                        self.bg_instances.len() as i32,
                    );
                }

                for &(tex, ref quad) in &self.pending_images {
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    let raw_bytes = std::slice::from_raw_parts(
                        (quad as *const QuadInstance) as *const u8,
                        std::mem::size_of::<QuadInstance>(),
                    );
                    self.gl
                        .buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STREAM_DRAW);
                    self.gl.draw_arrays_instanced(glow::TRIANGLES, 0, 6, 1);
                }

                if !self.chrome_bg_instances.is_empty() {
                    // Exact premultiplied overwrite so menu/tab bars match bar_alpha without double-blending
                    self.gl.blend_func(glow::ONE, glow::ZERO);
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
                    let byte_len =
                        self.chrome_bg_instances.len() * std::mem::size_of::<QuadInstance>();
                    let raw_bytes = std::slice::from_raw_parts(
                        self.chrome_bg_instances.as_ptr() as *const u8,
                        byte_len,
                    );
                    self.gl
                        .buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STREAM_DRAW);
                    self.gl.draw_arrays_instanced(
                        glow::TRIANGLES,
                        0,
                        6,
                        self.chrome_bg_instances.len() as i32,
                    );
                    self.gl.blend_func_separate(
                        glow::SRC_ALPHA,
                        glow::ONE_MINUS_SRC_ALPHA,
                        glow::ONE,
                        glow::ONE_MINUS_SRC_ALPHA,
                    );
                }

                if !self.overlay_instances.is_empty() {
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_tex));
                    let byte_len =
                        self.overlay_instances.len() * std::mem::size_of::<QuadInstance>();
                    let raw_bytes = std::slice::from_raw_parts(
                        self.overlay_instances.as_ptr() as *const u8,
                        byte_len,
                    );
                    self.gl
                        .buffer_data_u8_slice(glow::ARRAY_BUFFER, raw_bytes, glow::STREAM_DRAW);
                    self.gl.draw_arrays_instanced(
                        glow::TRIANGLES,
                        0,
                        6,
                        self.overlay_instances.len() as i32,
                    );
                }
            }
        }

        self.gl_surface
            .swap_buffers(&self.gl_context)
            .map_err(|e| format!("Failed to swap GL buffers: {e}"))
    }
}

impl Drop for GpuRenderer {
    fn drop(&mut self) {
        unsafe {
            for tex in self.image_textures.values().copied() {
                self.gl.delete_texture(tex);
            }
            self.gl.delete_texture(self.atlas_tex);
            self.gl.delete_buffer(self.instance_vbo);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.program);
        }
    }
}
