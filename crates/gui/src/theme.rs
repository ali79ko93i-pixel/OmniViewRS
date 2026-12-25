use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke};

// PS2 Midnight & DualShock Palette
pub const BG_DEEP: Color32 = Color32::from_rgb(10, 14, 26);
pub const BG_PANEL: Color32 = Color32::from_rgb(16, 22, 39);
pub const BG_CARD: Color32 = Color32::from_rgb(22, 30, 52);
pub const BG_CARD_ALT: Color32 = Color32::from_rgb(28, 38, 66);
pub const BORDER: Color32 = Color32::from_rgb(44, 60, 102);

pub const ACCENT_BLUE: Color32 = Color32::from_rgb(56, 140, 255);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(56, 210, 235);
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_RED: Color32 = Color32::from_rgb(248, 113, 113);
pub const ACCENT_PINK: Color32 = Color32::from_rgb(232, 121, 249);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(251, 191, 36);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 242, 255);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(148, 163, 196);

/// PlayStation symbol colors
pub const PS_TRIANGLE: Color32 = Color32::from_rgb(45, 212, 160);
pub const PS_CIRCLE: Color32 = Color32::from_rgb(255, 102, 102);
pub const PS_CROSS: Color32 = Color32::from_rgb(104, 164, 255);
pub const PS_SQUARE: Color32 = Color32::from_rgb(240, 118, 226);

pub fn apply_theme(ctx: &egui::Context) {
    load_arabic_fonts(ctx);

    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = BG_DEEP;
    style.visuals.window_fill = BG_PANEL;
    style.visuals.extreme_bg_color = Color32::from_rgb(8, 11, 20);
    style.visuals.faint_bg_color = BG_CARD;
    style.visuals.widgets.noninteractive.bg_fill = BG_CARD;
    style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    style.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    style.visuals.widgets.inactive.bg_fill = BG_CARD_ALT;
    style.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    style.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    style.visuals.widgets.inactive.rounding = Rounding::same(8.0);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(38, 56, 98);
    style.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT_BLUE);
    style.visuals.widgets.hovered.rounding = Rounding::same(8.0);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(44, 78, 148);
    style.visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_CYAN);
    style.visuals.widgets.active.rounding = Rounding::same(8.0);
    style.visuals.selection.bg_fill = Color32::from_rgb(36, 92, 186);
    style.visuals.selection.stroke = Stroke::new(1.0, ACCENT_CYAN);
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    ctx.set_style(style);
}

fn load_arabic_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\tahoma.ttf",
        r"C:\Windows\Fonts\arial.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert("arabic_ui".to_owned(), FontData::from_owned(bytes));
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
                fam.insert(0, "arabic_ui".to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&FontFamily::Monospace) {
                fam.push("arabic_ui".to_owned());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_CARD)
        .stroke(Stroke::new(1.0, BORDER))
        .rounding(Rounding::same(12.0))
        .inner_margin(egui::Margin::same(16.0))
}

pub fn status_pill(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::none()
        .fill(color.linear_multiply(0.16))
        .stroke(Stroke::new(1.0, color.linear_multiply(0.65)))
        .rounding(Rounding::same(16.0))
        .inner_margin(egui::Margin::symmetric(10.0, 4.0))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(ar(label)).color(color).size(12.5).strong());
        });
}

// ---------------------------------------------------------------------------
// Minimal self-contained Arabic shaping + BiDi ordering for egui
// ---------------------------------------------------------------------------

pub fn ar(input: &str) -> String {
    if !input.chars().any(is_arabic_char) {
        return input.to_string();
    }
    let mut lines = Vec::new();
    for line in input.split('\n') {
        lines.push(shape_line(line));
    }
    lines.join("\n")
}

fn is_arabic_char(c: char) -> bool {
    matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF)
}

fn is_diacritic(c: char) -> bool {
    matches!(c as u32, 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED)
}

fn mirror_paren(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        _ => c,
    }
}

fn shape_arabic_word(word: &str) -> String {
    let chars: Vec<char> = word.chars().filter(|&c| !is_diacritic(c)).collect();
    let len = chars.len();
    let mut out = String::with_capacity(word.len());
    let mut i = 0;
    while i < len {
        let c = chars[i];
        // Lam-Alif ligatures
        if c == '\u{0644}' && i + 1 < len {
            let next = chars[i + 1];
            let prev_joins = i > 0 && joins_left(chars[i - 1]);
            let lig = match next {
                '\u{0622}' => Some(if prev_joins { '\u{FEF6}' } else { '\u{FEF5}' }),
                '\u{0623}' => Some(if prev_joins { '\u{FEF8}' } else { '\u{FEF7}' }),
                '\u{0625}' => Some(if prev_joins { '\u{FEFA}' } else { '\u{FEF9}' }),
                '\u{0627}' => Some(if prev_joins { '\u{FEFC}' } else { '\u{FEFB}' }),
                _ => None,
            };
            if let Some(ch) = lig {
                out.push(ch);
                i += 2;
                continue;
            }
        }
        if let Some(forms) = arabic_forms(c) {
            let prev_joins = i > 0 && joins_left(chars[i - 1]);
            let next_joins = i + 1 < len && joins_right(chars[i + 1]);
            let shaped = match (prev_joins, next_joins) {
                (true, true) => forms.3,
                (true, false) => forms.1,
                (false, true) => forms.2,
                (false, false) => forms.0,
            };
            out.push(shaped);
        } else {
            out.push(mirror_paren(c));
        }
        i += 1;
    }
    out.chars().rev().collect()
}

fn shape_line(line: &str) -> String {
    // Split into runs of (is_rtl, text) keeping ASCII/numbers/versions in LTR order.
    let mut tokens: Vec<(bool, String)> = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if is_arabic_char(c) {
            let mut s = String::new();
            while i < chars.len() && (is_arabic_char(chars[i]) || is_diacritic(chars[i])) {
                s.push(chars[i]);
                i += 1;
            }
            tokens.push((true, shape_arabic_word(&s)));
        } else if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':' | '+' | '#' | '%' | '△' | '○' | '×' | '□') {
            let start = i;
            let mut s = String::new();
            while i < chars.len()
                && !is_arabic_char(chars[i])
                && (chars[i].is_ascii_alphanumeric()
                    || matches!(chars[i], '_' | '-' | '.' | '/' | ':' | '+' | '#' | '%' | ' ' | '△' | '○' | '×' | '□'))
            {
                s.push(chars[i]);
                i += 1;
            }
            if i == start {
                tokens.push((true, c.to_string()));
                i += 1;
                continue;
            }
            let trimmed_end = s.trim_end_matches(' ');
            let trailing_spaces = s.len() - trimmed_end.len();
            if !trimmed_end.is_empty() {
                tokens.push((false, trimmed_end.to_string()));
            }
            for _ in 0..trailing_spaces {
                tokens.push((true, " ".to_string()));
            }
        } else {
            let ch = mirror_paren(c);
            tokens.push((true, ch.to_string()));
            i += 1;
        }
    }

    let mut out = String::new();
    for (_, seg) in tokens.into_iter().rev() {
        out.push_str(&seg);
    }
    out
}

fn arabic_forms(c: char) -> Option<(char, char, char, char)> {
    // (isolated, final, initial, medial)
    let f = match c {
        '\u{0621}' => ('\u{FE80}', '\u{FE80}', '\u{FE80}', '\u{FE80}'),
        '\u{0622}' => ('\u{FE81}', '\u{FE82}', '\u{FE81}', '\u{FE82}'),
        '\u{0623}' => ('\u{FE83}', '\u{FE84}', '\u{FE83}', '\u{FE84}'),
        '\u{0624}' => ('\u{FE85}', '\u{FE86}', '\u{FE85}', '\u{FE86}'),
        '\u{0625}' => ('\u{FE87}', '\u{FE88}', '\u{FE87}', '\u{FE88}'),
        '\u{0626}' => ('\u{FE89}', '\u{FE8A}', '\u{FE8B}', '\u{FE8C}'),
        '\u{0627}' => ('\u{FE8D}', '\u{FE8E}', '\u{FE8D}', '\u{FE8E}'),
        '\u{0628}' => ('\u{FE8F}', '\u{FE90}', '\u{FE91}', '\u{FE92}'),
        '\u{0629}' => ('\u{FE93}', '\u{FE94}', '\u{FE93}', '\u{FE94}'),
        '\u{062A}' => ('\u{FE95}', '\u{FE96}', '\u{FE97}', '\u{FE98}'),
        '\u{062B}' => ('\u{FE99}', '\u{FE9A}', '\u{FE9B}', '\u{FE9C}'),
        '\u{062C}' => ('\u{FE9D}', '\u{FE9E}', '\u{FE9F}', '\u{FEA0}'),
        '\u{062D}' => ('\u{FEA1}', '\u{FEA2}', '\u{FEA3}', '\u{FEA4}'),
        '\u{062E}' => ('\u{FEA5}', '\u{FEA6}', '\u{FEA7}', '\u{FEA8}'),
        '\u{062F}' => ('\u{FEA9}', '\u{FEAA}', '\u{FEA9}', '\u{FEAA}'),
        '\u{0630}' => ('\u{FEAB}', '\u{FEAC}', '\u{FEAB}', '\u{FEAC}'),
        '\u{0631}' => ('\u{FEAD}', '\u{FEAE}', '\u{FEAD}', '\u{FEAE}'),
        '\u{0632}' => ('\u{FEAF}', '\u{FEB0}', '\u{FEAF}', '\u{FEB0}'),
        '\u{0633}' => ('\u{FEB1}', '\u{FEB2}', '\u{FEB3}', '\u{FEB4}'),
        '\u{0634}' => ('\u{FEB5}', '\u{FEB6}', '\u{FEB7}', '\u{FEB8}'),
        '\u{0635}' => ('\u{FEB9}', '\u{FEBA}', '\u{FEBB}', '\u{FEBC}'),
        '\u{0636}' => ('\u{FEBD}', '\u{FEBE}', '\u{FEBF}', '\u{FEC0}'),
        '\u{0637}' => ('\u{FEC1}', '\u{FEC2}', '\u{FEC3}', '\u{FEC4}'),
        '\u{0638}' => ('\u{FEC5}', '\u{FEC6}', '\u{FEC7}', '\u{FEC8}'),
        '\u{0639}' => ('\u{FEC9}', '\u{FECA}', '\u{FECB}', '\u{FECC}'),
        '\u{063A}' => ('\u{FECD}', '\u{FECE}', '\u{FECF}', '\u{FED0}'),
        '\u{0641}' => ('\u{FED1}', '\u{FED2}', '\u{FED3}', '\u{FED4}'),
        '\u{0642}' => ('\u{FED5}', '\u{FED6}', '\u{FED7}', '\u{FED8}'),
        '\u{0643}' => ('\u{FED9}', '\u{FEDA}', '\u{FEDB}', '\u{FEDC}'),
        '\u{0644}' => ('\u{FEDD}', '\u{FEDE}', '\u{FEDF}', '\u{FEE0}'),
        '\u{0645}' => ('\u{FEE1}', '\u{FEE2}', '\u{FEE3}', '\u{FEE4}'),
        '\u{0646}' => ('\u{FEE5}', '\u{FEE6}', '\u{FEE7}', '\u{FEE8}'),
        '\u{0647}' => ('\u{FEE9}', '\u{FEEA}', '\u{FEEB}', '\u{FEEC}'),
        '\u{0648}' => ('\u{FEED}', '\u{FEEE}', '\u{FEED}', '\u{FEEE}'),
        '\u{0649}' => ('\u{FEEF}', '\u{FEF0}', '\u{FEEF}', '\u{FEF0}'),
        '\u{064A}' => ('\u{FEF1}', '\u{FEF2}', '\u{FEF3}', '\u{FEF4}'),
        '\u{0640}' => ('\u{0640}', '\u{0640}', '\u{0640}', '\u{0640}'),
        _ => return None,
    };
    Some(f)
}

fn joins_left(c: char) -> bool {
    matches!(
        c,
        '\u{0626}'
            | '\u{0628}'
            | '\u{062A}'
            | '\u{062B}'
            | '\u{062C}'
            | '\u{062D}'
            | '\u{062E}'
            | '\u{0633}'
            | '\u{0634}'
            | '\u{0635}'
            | '\u{0636}'
            | '\u{0637}'
            | '\u{0638}'
            | '\u{0639}'
            | '\u{063A}'
            | '\u{0641}'
            | '\u{0642}'
            | '\u{0643}'
            | '\u{0644}'
            | '\u{0645}'
            | '\u{0646}'
            | '\u{0647}'
            | '\u{064A}'
            | '\u{0640}'
    )
}

fn joins_right(c: char) -> bool {
    arabic_forms(c).is_some() && c != '\u{0621}'
}
