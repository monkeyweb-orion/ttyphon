/// Supported UI locales for ttyphon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Locale {
    EnUs,
    PtBr,
    EsEs,
    FrFr,
    DeDe,
}

pub const LANGUAGE_CHOICES: &[&str] = &["auto", "pt-BR", "en-US", "es-ES", "fr-FR", "de-DE"];

impl Locale {
    /// Parses a locale code (e.g. `"pt-BR"`, `"pt_BR.UTF-8"`, `"es"`, `"fr_FR"`).
    pub fn from_code(code: &str) -> Option<Self> {
        let norm = code
            .split(['.', '@', ':'])
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if norm.starts_with("pt") {
            Some(Self::PtBr)
        } else if norm.starts_with("en") {
            Some(Self::EnUs)
        } else if norm.starts_with("es") {
            Some(Self::EsEs)
        } else if norm.starts_with("fr") {
            Some(Self::FrFr)
        } else if norm.starts_with("de") {
            Some(Self::DeDe)
        } else {
            None
        }
    }

    /// Detects the active Linux OS locale from standard POSIX environment variables,
    /// falling back to `en-US` when unset or unsupported.
    pub fn detect_system() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANG", "LANGUAGE"] {
            if let Ok(val) = std::env::var(var) {
                for part in val.split(':') {
                    if let Some(loc) = Self::from_code(part) {
                        return loc;
                    }
                }
            }
        }
        Self::EnUs
    }

    /// Resolves a configured language string (`"auto"` or explicit locale code).
    pub fn resolve(configured: &str) -> Self {
        let trimmed = configured.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            Self::detect_system()
        } else {
            Self::from_code(trimmed).unwrap_or_else(Self::detect_system)
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::EnUs => "en-US",
            Self::PtBr => "pt-BR",
            Self::EsEs => "es-ES",
            Self::FrFr => "fr-FR",
            Self::DeDe => "de-DE",
        }
    }

    pub const fn native_name(self) -> &'static str {
        match self {
            Self::EnUs => "English (US)",
            Self::PtBr => "Português (BR)",
            Self::EsEs => "Español",
            Self::FrFr => "Français",
            Self::DeDe => "Deutsch",
        }
    }

    pub const fn strings(self) -> &'static Strings {
        match self {
            Self::EnUs => &EN_US,
            Self::PtBr => &PT_BR,
            Self::EsEs => &ES_ES,
            Self::FrFr => &FR_FR,
            Self::DeDe => &DE_DE,
        }
    }
}

/// Complete, compile-time-verified UI string table.
#[derive(Debug, Clone, Copy)]
pub struct Strings {
    // Menu bar categories
    pub menu_file: &'static str,
    pub menu_edit: &'static str,
    pub menu_view: &'static str,
    pub menu_terminal: &'static str,

    // Menu items
    pub act_new_tab: &'static str,
    pub act_split_h: &'static str,
    pub act_split_v: &'static str,
    pub act_close_pane: &'static str,
    pub act_quit: &'static str,
    pub act_copy: &'static str,
    pub act_paste: &'static str,
    pub act_copy_last_cmd: &'static str,
    pub act_search_scrollback: &'static str,
    pub act_search_short: &'static str,
    pub act_clear_screen: &'static str,
    pub act_preferences: &'static str,
    pub act_zoom_in: &'static str,
    pub act_zoom_out: &'static str,
    pub act_zoom_reset: &'static str,
    pub act_toggle_pane_zoom: &'static str,
    pub act_equalize_splits: &'static str,
    pub act_command_palette: &'static str,
    pub act_rename_tab: &'static str,
    pub act_prev_prompt: &'static str,
    pub act_next_prompt: &'static str,
    pub act_hide_menu_bar: &'static str,
    pub act_toggle_menu_bar: &'static str,
    pub act_reset_terminal: &'static str,
    pub act_toggle_ipc: &'static str,
    pub act_copy_mcp_config: &'static str,
    pub act_copy_shell_integration: &'static str,

    // Search & Modal overlays
    pub search_prompt: &'static str,
    pub palette_title: &'static str,
    pub rename_tab_prompt: &'static str,
    pub confirm_close_title: &'static str,
    pub confirm_close_body: &'static str,
    pub confirm_mcp_title: &'static str,
    pub btn_allow: &'static str,
    pub btn_deny: &'static str,

    // Preferences dialog
    pub prefs_title: &'static str,
    pub pref_language: &'static str,
    pub pref_theme: &'static str,
    pub pref_opacity: &'static str,
    pub pref_transparent_chrome: &'static str,
    pub pref_font_family: &'static str,
    pub pref_font_size: &'static str,
    pub pref_padding: &'static str,
    pub pref_window_size: &'static str,
    pub pref_scrollback: &'static str,
    pub pref_cursor_style: &'static str,
    pub pref_cursor_blink: &'static str,
    pub pref_menu_bar: &'static str,
    pub pref_renderer: &'static str,
    pub pref_osc52: &'static str,
    pub pref_ipc_enabled: &'static str,
    pub pref_ipc_execute: &'static str,
    pub val_auto: &'static str,
    pub val_system_default: &'static str,
    pub val_custom: &'static str,
    pub val_on: &'static str,
    pub val_off: &'static str,
    pub val_cursor_block: &'static str,
    pub val_cursor_bar: &'static str,
    pub val_cursor_underline: &'static str,
    pub val_mcp_ask: &'static str,
    pub val_mcp_readonly: &'static str,
    pub val_mcp_auto: &'static str,
    pub val_lines_suffix: &'static str,
    pub btn_copy_mcp: &'static str,
    pub btn_save_toml: &'static str,
    pub btn_close: &'static str,
    pub msg_copied_mcp: &'static str,
    pub msg_saved_toml: &'static str,
    pub msg_error_prefix: &'static str,
}

const EN_US: Strings = Strings {
    menu_file: "File",
    menu_edit: "Edit",
    menu_view: "View",
    menu_terminal: "Terminal",

    act_new_tab: "New Tab",
    act_split_h: "Split Horizontal",
    act_split_v: "Split Vertical",
    act_close_pane: "Close Pane",
    act_quit: "Quit",
    act_copy: "Copy",
    act_paste: "Paste",
    act_copy_last_cmd: "Copy Last Command",
    act_search_scrollback: "Search Scrollback",
    act_search_short: "Search",
    act_clear_screen: "Clear Screen",
    act_preferences: "Preferences...",
    act_zoom_in: "Zoom In",
    act_zoom_out: "Zoom Out",
    act_zoom_reset: "Reset Font Size",
    act_toggle_pane_zoom: "Toggle Pane Zoom",
    act_equalize_splits: "Equalize Splits",
    act_command_palette: "Command Palette...",
    act_rename_tab: "Rename Tab...",
    act_prev_prompt: "Jump to Previous Prompt",
    act_next_prompt: "Jump to Next Prompt",
    act_hide_menu_bar: "Hide Menu Bar",
    act_toggle_menu_bar: "Toggle Menu Bar",
    act_reset_terminal: "Reset Terminal",
    act_toggle_ipc: "Toggle IPC / MCP",
    act_copy_mcp_config: "Copy MCP Config JSON",
    act_copy_shell_integration: "Copy Shell Integration Snippet",

    search_prompt: "Find",
    palette_title: "Command Palette",
    rename_tab_prompt: "Rename Tab",
    confirm_close_title: "Process Still Running",
    confirm_close_body: "A foreground process is running in this pane. Close anyway?",
    confirm_mcp_title: "MCP Execute Approval",
    btn_allow: "Allow (Enter)",
    btn_deny: "Deny (Esc)",

    prefs_title: "Preferences — ttyphon",
    pref_language: "Language",
    pref_theme: "Color Theme",
    pref_opacity: "Window Opacity",
    pref_transparent_chrome: "Transparent Bars",
    pref_font_family: "System Font",
    pref_font_size: "Font Size",
    pref_padding: "Padding",
    pref_window_size: "Initial Size",
    pref_scrollback: "Scrollback History",
    pref_cursor_style: "Cursor Style",
    pref_cursor_blink: "Cursor Blink",
    pref_menu_bar: "Menu Bar",
    pref_renderer: "Renderer (restart)",
    pref_osc52: "OSC 52 Clipboard",
    pref_ipc_enabled: "IPC / MCP Server (AI)",
    pref_ipc_execute: "IPC: Remote Execute",
    val_auto: "Auto",
    val_system_default: "System (Default)",
    val_custom: "Custom",
    val_on: "On",
    val_off: "Off",
    val_cursor_block: "Block",
    val_cursor_bar: "Bar",
    val_cursor_underline: "Underline",
    val_mcp_ask: "Ask in UI",
    val_mcp_readonly: "Read-Only",
    val_mcp_auto: "Auto-Allow",
    val_lines_suffix: "lines",
    btn_copy_mcp: "Copy MCP",
    btn_save_toml: "Save TOML",
    btn_close: "Close",
    msg_copied_mcp: "MCP JSON copied!",
    msg_saved_toml: "Saved to ttyphon.toml!",
    msg_error_prefix: "Error",
};

const PT_BR: Strings = Strings {
    menu_file: "Arquivo",
    menu_edit: "Editar",
    menu_view: "Exibir",
    menu_terminal: "Terminal",

    act_new_tab: "Nova Aba",
    act_split_h: "Dividir Horizontal",
    act_split_v: "Dividir Vertical",
    act_close_pane: "Fechar Painel",
    act_quit: "Sair",
    act_copy: "Copiar",
    act_paste: "Colar",
    act_copy_last_cmd: "Copiar Último Comando",
    act_search_scrollback: "Buscar no Scrollback",
    act_search_short: "Buscar",
    act_clear_screen: "Limpar Tela",
    act_preferences: "Preferências...",
    act_zoom_in: "Aumentar Fonte",
    act_zoom_out: "Diminuir Fonte",
    act_zoom_reset: "Resetar Fonte",
    act_toggle_pane_zoom: "Maximizar/Restaurar Painel",
    act_equalize_splits: "Equalizar Divisões",
    act_command_palette: "Paleta de Comandos...",
    act_rename_tab: "Renomear Aba...",
    act_prev_prompt: "Ir para Prompt Anterior",
    act_next_prompt: "Ir para Próximo Prompt",
    act_hide_menu_bar: "Ocultar Barra de Menu",
    act_toggle_menu_bar: "Alternar Barra de Menu",
    act_reset_terminal: "Resetar Terminal",
    act_toggle_ipc: "Alternar IPC / MCP",
    act_copy_mcp_config: "Copiar Config MCP (JSON)",
    act_copy_shell_integration: "Copiar Shell Integration",

    search_prompt: "Buscar",
    palette_title: "Paleta de Comandos",
    rename_tab_prompt: "Renomear Aba",
    confirm_close_title: "Processo em Execução",
    confirm_close_body: "Há um processo ativo neste painel. Fechar mesmo assim?",
    confirm_mcp_title: "Aprovação de Execução MCP",
    btn_allow: "Permitir (Enter)",
    btn_deny: "Recusar (Esc)",

    prefs_title: "Preferências — ttyphon",
    pref_language: "Idioma",
    pref_theme: "Tema de Cores",
    pref_opacity: "Opacidade da Janela",
    pref_transparent_chrome: "Barras Transparentes",
    pref_font_family: "Fonte do Sistema",
    pref_font_size: "Tamanho da Fonte",
    pref_padding: "Espaçamento (Padding)",
    pref_window_size: "Tamanho Inicial",
    pref_scrollback: "Histórico (Scrollback)",
    pref_cursor_style: "Estilo do Cursor",
    pref_cursor_blink: "Cursor Piscante",
    pref_menu_bar: "Barra de Menu",
    pref_renderer: "Renderizador (reiniciar)",
    pref_osc52: "Clipboard OSC 52",
    pref_ipc_enabled: "Servidor IPC / MCP (IA)",
    pref_ipc_execute: "IPC: Execução Remota",
    val_auto: "Auto",
    val_system_default: "Sistema (Padrão)",
    val_custom: "Customizado",
    val_on: "Ligado",
    val_off: "Desligado",
    val_cursor_block: "Bloco",
    val_cursor_bar: "Barra",
    val_cursor_underline: "Sublinhado",
    val_mcp_ask: "Aprovar na UI",
    val_mcp_readonly: "Somente Leitura",
    val_mcp_auto: "Automático",
    val_lines_suffix: "linhas",
    btn_copy_mcp: "Copiar MCP",
    btn_save_toml: "Salvar TOML",
    btn_close: "Fechar",
    msg_copied_mcp: "Config MCP copiada!",
    msg_saved_toml: "Salvo em ttyphon.toml!",
    msg_error_prefix: "Erro",
};

const ES_ES: Strings = Strings {
    menu_file: "Archivo",
    menu_edit: "Editar",
    menu_view: "Ver",
    menu_terminal: "Terminal",

    act_new_tab: "Nueva Pestaña",
    act_split_h: "Dividir Horizontal",
    act_split_v: "Dividir Vertical",
    act_close_pane: "Cerrar Panel",
    act_quit: "Salir",
    act_copy: "Copiar",
    act_paste: "Pegar",
    act_copy_last_cmd: "Copiar Último Comando",
    act_search_scrollback: "Buscar en Historial",
    act_search_short: "Buscar",
    act_clear_screen: "Limpiar Pantalla",
    act_preferences: "Preferencias...",
    act_zoom_in: "Aumentar Fuente",
    act_zoom_out: "Reducir Fuente",
    act_zoom_reset: "Restablecer Fuente",
    act_toggle_pane_zoom: "Alternar Zoom de Panel",
    act_equalize_splits: "Igualar Divisiones",
    act_command_palette: "Paleta de Comandos...",
    act_rename_tab: "Renombrar Pestaña...",
    act_prev_prompt: "Ir al Prompt Anterior",
    act_next_prompt: "Ir al Siguiente Prompt",
    act_hide_menu_bar: "Ocultar Barra de Menú",
    act_toggle_menu_bar: "Alternar Barra de Menú",
    act_reset_terminal: "Reiniciar Terminal",
    act_toggle_ipc: "Alternar IPC / MCP",
    act_copy_mcp_config: "Copiar Config MCP (JSON)",
    act_copy_shell_integration: "Copiar Integración de Shell",

    search_prompt: "Buscar",
    palette_title: "Paleta de Comandos",
    rename_tab_prompt: "Renombrar Pestaña",
    confirm_close_title: "Proceso en Ejecución",
    confirm_close_body: "Hay un proceso activo en este panel. ¿Cerrar de todos modos?",
    confirm_mcp_title: "Aprobación de Ejecución MCP",
    btn_allow: "Permitir (Enter)",
    btn_deny: "Rechazar (Esc)",

    prefs_title: "Preferencias — ttyphon",
    pref_language: "Idioma",
    pref_theme: "Tema de Colores",
    pref_opacity: "Opacidad de Ventana",
    pref_transparent_chrome: "Barras Transparentes",
    pref_font_family: "Fuente del Sistema",
    pref_font_size: "Tamaño de Fuente",
    pref_padding: "Espaciado (Padding)",
    pref_window_size: "Tamaño Inicial",
    pref_scrollback: "Historial (Scrollback)",
    pref_cursor_style: "Estilo de Cursor",
    pref_cursor_blink: "Cursor Parpadeante",
    pref_menu_bar: "Barra de Menú",
    pref_renderer: "Renderizador (reiniciar)",
    pref_osc52: "Portapapeles OSC 52",
    pref_ipc_enabled: "Servidor IPC / MCP (IA)",
    pref_ipc_execute: "IPC: Ejecución Remota",
    val_auto: "Auto",
    val_system_default: "Sistema (Predet.)",
    val_custom: "Personalizado",
    val_on: "Activado",
    val_off: "Desactivado",
    val_cursor_block: "Bloque",
    val_cursor_bar: "Barra",
    val_cursor_underline: "Subrayado",
    val_mcp_ask: "Preguntar en UI",
    val_mcp_readonly: "Solo Lectura",
    val_mcp_auto: "Automático",
    val_lines_suffix: "líneas",
    btn_copy_mcp: "Copiar MCP",
    btn_save_toml: "Guardar TOML",
    btn_close: "Cerrar",
    msg_copied_mcp: "¡Config MCP copiada!",
    msg_saved_toml: "¡Guardado en ttyphon.toml!",
    msg_error_prefix: "Error",
};

const FR_FR: Strings = Strings {
    menu_file: "Fichier",
    menu_edit: "Édition",
    menu_view: "Affichage",
    menu_terminal: "Terminal",

    act_new_tab: "Nouvel Onglet",
    act_split_h: "Scinder Horizontalement",
    act_split_v: "Scinder Verticalement",
    act_close_pane: "Fermer le Volet",
    act_quit: "Quitter",
    act_copy: "Copier",
    act_paste: "Coller",
    act_copy_last_cmd: "Copier Dernière Commande",
    act_search_scrollback: "Rechercher l'Historique",
    act_search_short: "Rechercher",
    act_clear_screen: "Effacer l'Écran",
    act_preferences: "Préférences...",
    act_zoom_in: "Agrandir la Police",
    act_zoom_out: "Réduire la Police",
    act_zoom_reset: "Réinitialiser la Police",
    act_toggle_pane_zoom: "Zoomer le Volet",
    act_equalize_splits: "Égaliser les Volets",
    act_command_palette: "Palette de Commandes...",
    act_rename_tab: "Renommer l'Onglet...",
    act_prev_prompt: "Prompt Précédent",
    act_next_prompt: "Prompt Suivant",
    act_hide_menu_bar: "Masquer la Barre de Menu",
    act_toggle_menu_bar: "Afficher/Masquer Menu",
    act_reset_terminal: "Réinitialiser le Terminal",
    act_toggle_ipc: "Activer/Désactiver IPC",
    act_copy_mcp_config: "Copier Config MCP (JSON)",
    act_copy_shell_integration: "Copier Intégration Shell",

    search_prompt: "Chercher",
    palette_title: "Palette de Commandes",
    rename_tab_prompt: "Renommer l'Onglet",
    confirm_close_title: "Processus Actif",
    confirm_close_body: "Un processus est actif dans ce volet. Fermer quand même ?",
    confirm_mcp_title: "Approbation d'Exécution MCP",
    btn_allow: "Autoriser (Entrée)",
    btn_deny: "Refuser (Échap)",

    prefs_title: "Préférences — ttyphon",
    pref_language: "Langue",
    pref_theme: "Thème de Couleurs",
    pref_opacity: "Opacité de la Fenêtre",
    pref_transparent_chrome: "Barres Transparentes",
    pref_font_family: "Police Système",
    pref_font_size: "Taille de Police",
    pref_padding: "Marge Interne",
    pref_window_size: "Taille Initiale",
    pref_scrollback: "Historique (Scrollback)",
    pref_cursor_style: "Style du Curseur",
    pref_cursor_blink: "Curseur Clignotant",
    pref_menu_bar: "Barre de Menu",
    pref_renderer: "Rendu (redémarrer)",
    pref_osc52: "Presse-papiers OSC 52",
    pref_ipc_enabled: "Serveur IPC / MCP (IA)",
    pref_ipc_execute: "IPC : Exécution Distante",
    val_auto: "Auto",
    val_system_default: "Système (Défaut)",
    val_custom: "Personnalisé",
    val_on: "Activé",
    val_off: "Désactivé",
    val_cursor_block: "Bloc",
    val_cursor_bar: "Barre",
    val_cursor_underline: "Souligné",
    val_mcp_ask: "Demander (UI)",
    val_mcp_readonly: "Lecture Seule",
    val_mcp_auto: "Automatique",
    val_lines_suffix: "lignes",
    btn_copy_mcp: "Copier MCP",
    btn_save_toml: "Enregistrer",
    btn_close: "Fermer",
    msg_copied_mcp: "Config MCP copiée !",
    msg_saved_toml: "Enregistré dans ttyphon.toml !",
    msg_error_prefix: "Erreur",
};

const DE_DE: Strings = Strings {
    menu_file: "Datei",
    menu_edit: "Bearbeiten",
    menu_view: "Ansicht",
    menu_terminal: "Terminal",

    act_new_tab: "Neuer Tab",
    act_split_h: "Horizontal teilen",
    act_split_v: "Vertikal teilen",
    act_close_pane: "Bereich schließen",
    act_quit: "Beenden",
    act_copy: "Kopieren",
    act_paste: "Einfügen",
    act_copy_last_cmd: "Letzten Befehl kopieren",
    act_search_scrollback: "Verlauf durchsuchen",
    act_search_short: "Suchen",
    act_clear_screen: "Bildschirm leeren",
    act_preferences: "Einstellungen...",
    act_zoom_in: "Schrift vergrößern",
    act_zoom_out: "Schrift verkleinern",
    act_zoom_reset: "Schrift zurücksetzen",
    act_toggle_pane_zoom: "Bereich maximieren/herstellen",
    act_equalize_splits: "Bereiche ausgleichen",
    act_command_palette: "Befehlspalette...",
    act_rename_tab: "Tab umbenennen...",
    act_prev_prompt: "Zum vorherigen Prompt",
    act_next_prompt: "Zum nächsten Prompt",
    act_hide_menu_bar: "Menüleiste ausblenden",
    act_toggle_menu_bar: "Menüleiste umschalten",
    act_reset_terminal: "Terminal zurücksetzen",
    act_toggle_ipc: "IPC / MCP umschalten",
    act_copy_mcp_config: "MCP-Konfig (JSON) kopieren",
    act_copy_shell_integration: "Shell-Integration kopieren",

    search_prompt: "Suchen",
    palette_title: "Befehlspalette",
    rename_tab_prompt: "Tab umbenennen",
    confirm_close_title: "Prozess läuft noch",
    confirm_close_body: "In diesem Bereich läuft ein Prozess. Trotzdem schließen?",
    confirm_mcp_title: "MCP-Ausführung bestätigen",
    btn_allow: "Erlauben (Enter)",
    btn_deny: "Ablehnen (Esc)",

    prefs_title: "Einstellungen — ttyphon",
    pref_language: "Sprache",
    pref_theme: "Farbschema",
    pref_opacity: "Fenster-Deckkraft",
    pref_transparent_chrome: "Transparente Leisten",
    pref_font_family: "Systemschrift",
    pref_font_size: "Schriftgröße",
    pref_padding: "Innenabstand",
    pref_window_size: "Startgröße",
    pref_scrollback: "Verlauf (Scrollback)",
    pref_cursor_style: "Cursor-Stil",
    pref_cursor_blink: "Cursor-Blinken",
    pref_menu_bar: "Menüleiste",
    pref_renderer: "Renderer (Neustart)",
    pref_osc52: "OSC 52 Zwischenablage",
    pref_ipc_enabled: "IPC / MCP Server (KI)",
    pref_ipc_execute: "IPC: Remote-Ausführung",
    val_auto: "Auto",
    val_system_default: "System (Standard)",
    val_custom: "Benutzerdefiniert",
    val_on: "Ein",
    val_off: "Aus",
    val_cursor_block: "Block",
    val_cursor_bar: "Balken",
    val_cursor_underline: "Unterstrich",
    val_mcp_ask: "In UI fragen",
    val_mcp_readonly: "Nur Lesen",
    val_mcp_auto: "Automatisch",
    val_lines_suffix: "Zeilen",
    btn_copy_mcp: "MCP kopieren",
    btn_save_toml: "TOML speichern",
    btn_close: "Schließen",
    msg_copied_mcp: "MCP-JSON kopiert!",
    msg_saved_toml: "In ttyphon.toml gespeichert!",
    msg_error_prefix: "Fehler",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_posix_locale_strings() {
        assert_eq!(Locale::from_code("pt_BR.UTF-8"), Some(Locale::PtBr));
        assert_eq!(Locale::from_code("en_US.UTF-8"), Some(Locale::EnUs));
        assert_eq!(Locale::from_code("es_AR"), Some(Locale::EsEs));
        assert_eq!(Locale::from_code("fr_FR.UTF-8"), Some(Locale::FrFr));
        assert_eq!(Locale::from_code("de-DE"), Some(Locale::DeDe));
        assert_eq!(Locale::from_code("ja_JP.UTF-8"), None);
    }

    #[test]
    fn all_locales_have_non_empty_labels() {
        for loc in [
            Locale::EnUs,
            Locale::PtBr,
            Locale::EsEs,
            Locale::FrFr,
            Locale::DeDe,
        ] {
            let s = loc.strings();
            assert!(!s.menu_file.is_empty());
            assert!(!s.act_preferences.is_empty());
            assert!(!s.btn_save_toml.is_empty());
        }
    }
}
