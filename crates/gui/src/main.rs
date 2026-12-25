#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod theme;

use eframe::egui::{self, vec2, Color32, ColorImage, RichText, Rounding, Stroke, TextureHandle, TextureOptions};
use omniview_core::{
    decode_bytes, extract_strings, format_bytes, inspect_file, open_in_default_app, parse_csv,
    parse_markdown, parse_unity_info, read_hex_window, read_zip_entries, reveal_in_explorer,
    EncodingChoice, ExtractedString, FileKind, FileMeta, HexRow, MdBlock, UnityInfo, ZipEntry,
};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use theme::{
    ar, card_frame, status_pill, ACCENT_AMBER, ACCENT_BLUE, ACCENT_CYAN, ACCENT_GREEN, ACCENT_PINK,
    ACCENT_RED, BG_CARD, BG_CARD_ALT, BG_DEEP, BG_PANEL, BORDER, TEXT_MUTED, TEXT_PRIMARY,
};

const MAX_TEXT_BYTES: u64 = 16 * 1024 * 1024; // 16 MB safety cap for text preview
const MAX_IMAGE_BYTES: u64 = 48 * 1024 * 1024; // 48 MB safety cap for images
const MAX_STRINGS_SCAN: usize = 8 * 1024 * 1024; // 8 MB scan window for binary strings

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Preview,
    Text,
    Hex,
    Strings,
    Info,
}

impl ViewMode {
    fn label(self) -> &'static str {
        match self {
            Self::Preview => "معاينة ذكية",
            Self::Text => "نص خام",
            Self::Hex => "عارض Hex",
            Self::Strings => "النصوص المخفية",
            Self::Info => "معلومات الملف",
        }
    }
}

enum BgEvent {
    PickedFiles(Vec<PathBuf>),
    SaveTarget { dest: PathBuf, content: String },
    FileLoaded(Result<LoadedTabData, String>),
    DialogClosed,
}

struct LoadedTabData {
    meta: FileMeta,
    encoding: EncodingChoice,
    raw_bytes_cache: Vec<u8>,
    text_truncated: bool,
    text_cache: String,
    json_pretty: Option<String>,
    json_error: Option<String>,
    md_blocks: Vec<MdBlock>,
    csv_rows: Vec<Vec<String>>,
    zip_entries: Vec<ZipEntry>,
    zip_loaded: bool,
    unity_info: Option<UnityInfo>,
    image_rgba: Option<(usize, usize, Vec<u8>)>,
    image_error: Option<String>,
}

fn load_tab_background(path: PathBuf) -> Result<LoadedTabData, String> {
    let meta = inspect_file(&path).map_err(|e| format!("تعذّر فحص الملف: {}", e))?;
    let encoding = meta.suggested_encoding;
    let unity_info = meta.unity_info.clone().or_else(|| {
        if matches!(meta.kind, FileKind::UnityAsset | FileKind::UnityBundle) {
            parse_unity_info(&path).ok().flatten()
        } else {
            None
        }
    });

    let mut raw_bytes_cache = Vec::new();
    let mut text_truncated = false;
    let mut text_cache = String::new();
    let mut json_pretty = None;
    let mut json_error = None;
    let mut md_blocks = Vec::new();
    let mut csv_rows = Vec::new();
    let mut zip_entries = Vec::new();
    let mut zip_loaded = false;
    let mut image_rgba = None;
    let mut image_error = None;

    if meta.is_likely_text || meta.size <= 512 * 1024 {
        let limit = MAX_TEXT_BYTES.min(meta.size) as usize;
        text_truncated = meta.size > MAX_TEXT_BYTES;
        if let Ok(mut f) = File::open(&meta.path) {
            let mut buf = vec![0u8; limit];
            let mut total = 0;
            while total < buf.len() {
                match f.read(&mut buf[total..]) {
                    Ok(0) => break,
                    Ok(n) => total += n,
                    Err(_) => break,
                }
            }
            buf.truncate(total);
            raw_bytes_cache = buf;
            text_cache = decode_bytes(&raw_bytes_cache, encoding);
            match meta.kind {
                FileKind::Json => match serde_json::from_str::<serde_json::Value>(&text_cache) {
                    Ok(v) => json_pretty = serde_json::to_string_pretty(&v).ok(),
                    Err(e) => json_error = Some(e.to_string()),
                },
                FileKind::Markdown => md_blocks = parse_markdown(&text_cache),
                FileKind::Csv => csv_rows = parse_csv(&text_cache, ',', 500),
                FileKind::Tsv => csv_rows = parse_csv(&text_cache, '\t', 500),
                _ => {}
            }
        }
    }

    if meta.kind == FileKind::Image {
        if meta.size > MAX_IMAGE_BYTES {
            image_error = Some(format!(
                "حجم الصورة كبير جداً ({}) للمعاينة المباشرة.",
                format_bytes(meta.size)
            ));
        } else {
            match fs::read(&meta.path) {
                Ok(bytes) => match image::load_from_memory(&bytes) {
                    Ok(img) => {
                        let rgba = img.to_rgba8();
                        let w = rgba.width() as usize;
                        let h = rgba.height() as usize;
                        image_rgba = Some((w, h, rgba.into_raw()));
                    }
                    Err(e) => image_error = Some(format!("تعذّر فك الصورة: {}", e)),
                },
                Err(e) => image_error = Some(format!("تعذّر قراءة الملف: {}", e)),
            }
        }
    }

    if meta.kind == FileKind::Archive {
        if let Ok(entries) = read_zip_entries(&meta.path, 5000) {
            zip_entries = entries;
        }
        zip_loaded = true;
    }

    Ok(LoadedTabData {
        meta,
        encoding,
        raw_bytes_cache,
        text_truncated,
        text_cache,
        json_pretty,
        json_error,
        md_blocks,
        csv_rows,
        zip_entries,
        zip_loaded,
        unity_info,
        image_rgba,
        image_error,
    })
}

struct OpenTab {
    meta: FileMeta,
    view: ViewMode,
    encoding: EncodingChoice,
    raw_bytes_cache: Vec<u8>,
    text_truncated: bool,
    text_cache: String,
    json_pretty: Option<String>,
    json_error: Option<String>,
    json_minified: bool,
    md_blocks: Vec<MdBlock>,
    csv_rows: Vec<Vec<String>>,
    zip_entries: Vec<ZipEntry>,
    zip_loaded: bool,
    unity_info: Option<UnityInfo>,
    image_tex: Option<TextureHandle>,
    image_dims: Option<(usize, usize)>,
    image_zoom: f32,
    image_fit: bool,
    image_error: Option<String>,
    strings_cache: Vec<ExtractedString>,
    strings_loaded: bool,
    strings_min_len: usize,
    strings_utf16: bool,
    hex_jump_input: String,
    hex_cache_start: usize,
    hex_cache_rows: Vec<HexRow>,
    hex_error: Option<String>,
    show_line_numbers: bool,
    word_wrap: bool,
    search_query: String,
}

impl OpenTab {
    fn from_loaded(data: LoadedTabData, ctx: &egui::Context) -> Self {
        let mut image_tex = None;
        let mut image_dims = None;
        if let Some((w, h, pixels)) = data.image_rgba {
            let color_img = ColorImage::from_rgba_unmultiplied([w, h], &pixels);
            let tex = ctx.load_texture(
                format!("img_{}", data.meta.path.to_string_lossy()),
                color_img,
                TextureOptions::LINEAR,
            );
            image_dims = Some((w, h));
            image_tex = Some(tex);
        }

        Self {
            view: default_view_for(data.meta.kind),
            encoding: data.encoding,
            raw_bytes_cache: data.raw_bytes_cache,
            text_truncated: data.text_truncated,
            text_cache: data.text_cache,
            json_pretty: data.json_pretty,
            json_error: data.json_error,
            json_minified: false,
            md_blocks: data.md_blocks,
            csv_rows: data.csv_rows,
            zip_entries: data.zip_entries,
            zip_loaded: data.zip_loaded,
            unity_info: data.unity_info,
            image_tex,
            image_dims,
            image_zoom: 1.0,
            image_fit: true,
            image_error: data.image_error,
            strings_cache: Vec::new(),
            strings_loaded: false,
            strings_min_len: 4,
            strings_utf16: true,
            hex_jump_input: "0".into(),
            hex_cache_start: usize::MAX,
            hex_cache_rows: Vec::new(),
            hex_error: None,
            show_line_numbers: true,
            word_wrap: true,
            search_query: String::new(),
            meta: data.meta,
        }
    }

    fn load_text_buffer(&mut self) {
        let limit = MAX_TEXT_BYTES.min(self.meta.size) as usize;
        self.text_truncated = self.meta.size > MAX_TEXT_BYTES;
        if let Ok(mut f) = File::open(&self.meta.path) {
            let mut buf = vec![0u8; limit];
            let mut total = 0;
            while total < buf.len() {
                match f.read(&mut buf[total..]) {
                    Ok(0) => break,
                    Ok(n) => total += n,
                    Err(_) => break,
                }
            }
            buf.truncate(total);
            self.raw_bytes_cache = buf;
            self.redecode_text();
        }
    }

    fn redecode_text(&mut self) {
        self.text_cache = decode_bytes(&self.raw_bytes_cache, self.encoding);
        self.json_pretty = None;
        self.json_error = None;
        self.md_blocks.clear();
        self.csv_rows.clear();

        match self.meta.kind {
            FileKind::Json => match serde_json::from_str::<serde_json::Value>(&self.text_cache) {
                Ok(v) => {
                    let s = if self.json_minified {
                        serde_json::to_string(&v)
                    } else {
                        serde_json::to_string_pretty(&v)
                    };
                    self.json_pretty = s.ok();
                }
                Err(e) => {
                    self.json_error = Some(e.to_string());
                }
            },
            FileKind::Markdown => {
                self.md_blocks = parse_markdown(&self.text_cache);
            }
            FileKind::Csv => {
                self.csv_rows = parse_csv(&self.text_cache, ',', 500);
            }
            FileKind::Tsv => {
                self.csv_rows = parse_csv(&self.text_cache, '\t', 500);
            }
            _ => {}
        }
    }

    fn load_zip(&mut self) {
        if let Ok(entries) = read_zip_entries(&self.meta.path, 5000) {
            self.zip_entries = entries;
        }
        self.zip_loaded = true;
    }

    fn ensure_strings_loaded(&mut self) {
        if self.strings_loaded {
            return;
        }
        if let Ok(items) = extract_strings(
            &self.meta.path,
            self.strings_min_len,
            10_000,
            self.strings_utf16,
            MAX_STRINGS_SCAN,
        ) {
            self.strings_cache = items;
        }
        self.strings_loaded = true;
    }

    fn ensure_hex_window(&mut self, start_row: usize, needed_rows: usize) {
        let end_row = start_row.saturating_add(needed_rows);
        let cache_end = self.hex_cache_start.saturating_add(self.hex_cache_rows.len());
        if self.hex_cache_start != usize::MAX
            && start_row >= self.hex_cache_start
            && end_row <= cache_end
        {
            return;
        }
        let fetch_start = start_row.saturating_sub(32);
        let fetch_count = needed_rows.max(64) + 128;
        match read_hex_window(&self.meta.path, fetch_start, fetch_count) {
            Ok(rows) => {
                self.hex_cache_start = fetch_start;
                self.hex_cache_rows = rows;
                self.hex_error = None;
            }
            Err(e) => {
                self.hex_error = Some(e.to_string());
            }
        }
    }
}

fn default_view_for(kind: FileKind) -> ViewMode {
    match kind {
        FileKind::Markdown
        | FileKind::Json
        | FileKind::Csv
        | FileKind::Tsv
        | FileKind::Image
        | FileKind::Archive
        | FileKind::UnityAsset
        | FileKind::UnityBundle => ViewMode::Preview,
        FileKind::Xml | FileKind::Html | FileKind::Code | FileKind::Text => ViewMode::Text,
        FileKind::Pdf | FileKind::Sqlite | FileKind::Executable | FileKind::Binary => ViewMode::Hex,
    }
}

fn kind_color(kind: FileKind) -> Color32 {
    match kind {
        FileKind::Markdown => ACCENT_CYAN,
        FileKind::Json => ACCENT_AMBER,
        FileKind::Csv | FileKind::Tsv => ACCENT_GREEN,
        FileKind::Image => ACCENT_PINK,
        FileKind::Archive => Color32::from_rgb(167, 139, 250),
        FileKind::UnityAsset | FileKind::UnityBundle => Color32::from_rgb(96, 165, 250),
        FileKind::Pdf => ACCENT_RED,
        FileKind::Executable => Color32::from_rgb(251, 146, 60),
        FileKind::Sqlite => ACCENT_CYAN,
        FileKind::Code | FileKind::Xml | FileKind::Html => ACCENT_BLUE,
        FileKind::Text => TEXT_PRIMARY,
        FileKind::Binary => TEXT_MUTED,
    }
}

struct OmniViewApp {
    tabs: Vec<OpenTab>,
    active_tab: usize,
    recent_files: Vec<PathBuf>,
    show_sidebar: bool,
    status_msg: String,
    initial_args_loaded: bool,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
    dialog_open: bool,
    loading_count: usize,
}

impl Default for OmniViewApp {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self {
            tabs: Vec::new(),
            active_tab: 0,
            recent_files: Vec::new(),
            show_sidebar: true,
            status_msg: "جاهز — اسحب أي ملف هنا أو اضغط (فتح ملف)".into(),
            initial_args_loaded: false,
            tx,
            rx,
            dialog_open: false,
            loading_count: 0,
        }
    }
}

impl OmniViewApp {
    /// Opens the native file picker on a background thread so Windows/egui never freezes!
    fn open_file_dialog_async(&mut self, ctx: &egui::Context) {
        if self.dialog_open {
            return;
        }
        self.dialog_open = true;
        self.status_msg = "تم فتح نافذة اختيار الملفات...".into();
        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            let picked = rfd::FileDialog::new().pick_files();
            if let Some(paths) = picked {
                let _ = tx.send(BgEvent::PickedFiles(paths));
            }
            let _ = tx.send(BgEvent::DialogClosed);
            ctx_c.request_repaint();
        });
    }

    fn save_text_dialog_async(&mut self, default_name: String, content: String, ctx: &egui::Context) {
        if self.dialog_open {
            return;
        }
        self.dialog_open = true;
        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            if let Some(dest) = rfd::FileDialog::new()
                .set_file_name(&default_name)
                .save_file()
            {
                let _ = tx.send(BgEvent::SaveTarget { dest, content });
            }
            let _ = tx.send(BgEvent::DialogClosed);
            ctx_c.request_repaint();
        });
    }

    /// Loads any file on a background thread so huge .assets / .bak / .json files never freeze the UI!
    fn open_path_async(&mut self, path: PathBuf, ctx: &egui::Context) {
        if let Some(pos) = self.tabs.iter().position(|t| t.meta.path == path) {
            self.active_tab = pos;
            self.status_msg = format!("تم التبديل إلى: {}", self.tabs[pos].meta.name);
            return;
        }
        self.loading_count += 1;
        let fname = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        self.status_msg = format!("جارٍ فتح {} ...", fname);

        let tx = self.tx.clone();
        let ctx_c = ctx.clone();
        thread::spawn(move || {
            let res = load_tab_background(path);
            let _ = tx.send(BgEvent::FileLoaded(res));
            ctx_c.request_repaint();
        });
    }

    fn poll_bg_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::DialogClosed => {
                    self.dialog_open = false;
                }
                BgEvent::PickedFiles(paths) => {
                    for p in paths {
                        if p.is_file() {
                            self.open_path_async(p, ctx);
                        }
                    }
                }
                BgEvent::SaveTarget { dest, content } => match fs::write(&dest, content) {
                    Ok(_) => {
                        self.status_msg = format!("تم حفظ النسخة: {}", dest.to_string_lossy());
                    }
                    Err(e) => {
                        self.status_msg = format!("فشل الحفظ: {}", e);
                    }
                },
                BgEvent::FileLoaded(res) => {
                    self.loading_count = self.loading_count.saturating_sub(1);
                    match res {
                        Ok(data) => {
                            let path = data.meta.path.clone();
                            let name = data.meta.name.clone();
                            let kind_lbl = data.meta.kind.label_ar();
                            if let Some(pos) = self.tabs.iter().position(|t| t.meta.path == path) {
                                self.active_tab = pos;
                            } else {
                                let tab = OpenTab::from_loaded(data, ctx);
                                self.tabs.push(tab);
                                self.active_tab = self.tabs.len() - 1;
                            }
                            self.recent_files.retain(|p| p != &path);
                            self.recent_files.insert(0, path);
                            self.recent_files.truncate(12);
                            self.status_msg = format!("تم فتح {} ({})", name, kind_lbl);
                        }
                        Err(e) => {
                            self.status_msg = e;
                        }
                    }
                }
            }
        }
        if self.dialog_open || self.loading_count > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(120));
        }
    }
}

impl eframe::App for OmniViewApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_bg_events(ctx);

        if !self.initial_args_loaded {
            self.initial_args_loaded = true;
            for arg in std::env::args_os().skip(1) {
                let p = PathBuf::from(arg);
                if p.is_file() {
                    self.open_path_async(p, ctx);
                }
            }
        }

        // Handle Drag & Drop files
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for f in dropped {
            if let Some(path) = f.path {
                if path.is_file() {
                    self.open_path_async(path, ctx);
                }
            }
        }
        let is_hovering_file = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Top toolbar
        egui::TopBottomPanel::top("top_bar")
            .frame(egui::Frame::none().fill(BG_PANEL).inner_margin(egui::Margin::symmetric(12.0, 8.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("OmniViewRS")
                            .size(18.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    );
                    status_pill(ui, "v1.3", ACCENT_BLUE);
                    ui.separator();

                    let open_btn = egui::Button::new(
                        RichText::new(ar("فتح ملف +")).color(Color32::WHITE).strong(),
                    )
                    .fill(ACCENT_BLUE)
                    .rounding(Rounding::same(6.0));
                    if ui.add_enabled(!self.dialog_open, open_btn).clicked() {
                        self.open_file_dialog_async(ctx);
                    }

                    if !self.tabs.is_empty() {
                        let tab_idx = self.active_tab.min(self.tabs.len() - 1);
                        let path = self.tabs[tab_idx].meta.path.clone();

                        if ui
                            .button(ar("إظهار في المجلد"))
                            .on_hover_text(ar("فتح المجلد في مستكشف الملفات"))
                            .clicked()
                        {
                            reveal_in_explorer(&path);
                        }
                        if ui
                            .button(ar("البرنامج الافتراضي"))
                            .on_hover_text(ar("فتح الملف بالبرنامج الافتراضي في ويندوز"))
                            .clicked()
                        {
                            open_in_default_app(&path);
                        }
                        if ui
                            .add_enabled(!self.dialog_open, egui::Button::new(ar("حفظ نسخة نصية")))
                            .clicked()
                        {
                            let content = if !self.tabs[tab_idx].text_cache.is_empty() {
                                self.tabs[tab_idx].text_cache.clone()
                            } else {
                                self.tabs[tab_idx].ensure_strings_loaded();
                                self.tabs[tab_idx]
                                    .strings_cache
                                    .iter()
                                    .map(|s| format!("0x{:08X}\t{}\t{}", s.offset, s.kind, s.text))
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            };
                            let default_name = format!("{}.txt", self.tabs[tab_idx].meta.name);
                            self.save_text_dialog_async(default_name, content, ctx);
                        }
                    }

                    if self.loading_count > 0 {
                        ui.add(egui::Spinner::new().size(16.0));
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let sb_label = if self.show_sidebar {
                            "إخفاء التفاصيل"
                        } else {
                            "إظهار التفاصيل"
                        };
                        if ui.button(ar(sb_label)).clicked() {
                            self.show_sidebar = !self.show_sidebar;
                        }
                    });
                });
            });

        // Bottom status bar
        egui::TopBottomPanel::bottom("status_bar")
            .frame(egui::Frame::none().fill(BG_PANEL).inner_margin(egui::Margin::symmetric(12.0, 5.0)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(ar(&self.status_msg)).size(12.0).color(TEXT_MUTED));
                    if let Some(tab) = self.tabs.get(self.active_tab) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_bytes(tab.meta.size))
                                    .size(12.0)
                                    .color(ACCENT_CYAN),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(ar(tab.meta.kind.label_ar()))
                                    .size(12.0)
                                    .color(kind_color(tab.meta.kind)),
                            );
                            ui.separator();
                            ui.label(
                                RichText::new(tab.encoding.label())
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        });
                    }
                });
            });

        // Left sidebar: File metadata + Recent files
        if self.show_sidebar {
            egui::SidePanel::left("sidebar")
                .resizable(true)
                .default_width(245.0)
                .frame(egui::Frame::none().fill(BG_PANEL).inner_margin(egui::Margin::same(10.0)))
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if let Some(tab) = self.tabs.get(self.active_tab) {
                            card_frame().show(ui, |ui| {
                                ui.label(
                                    RichText::new(ar("تفاصيل الملف"))
                                        .size(14.0)
                                        .strong()
                                        .color(ACCENT_CYAN),
                                );
                                ui.add_space(6.0);
                                kv_row(ui, "الاسم", &tab.meta.name);
                                kv_row(
                                    ui,
                                    "الامتداد",
                                    if tab.meta.extension.is_empty() {
                                        "(بدون)"
                                    } else {
                                        &tab.meta.extension
                                    },
                                );
                                kv_row(ui, "الحجم", &format_bytes(tab.meta.size));
                                kv_row(ui, "النوع", tab.meta.kind.label_ar());
                                kv_row(ui, "الكشف", &tab.meta.detected_note);
                                if let Some((w, h)) = tab.image_dims {
                                    kv_row(ui, "الأبعاد", &format!("{} × {}", w, h));
                                }
                                if let Some(u) = &tab.unity_info {
                                    ui.add_space(4.0);
                                    ui.label(
                                        RichText::new(ar("بيانات Unity"))
                                            .size(12.0)
                                            .strong()
                                            .color(ACCENT_BLUE),
                                    );
                                    kv_row(ui, "الحاوية", &u.container);
                                    kv_row(ui, "الإصدار", &u.unity_version);
                                    kv_row(ui, "Format", &u.format_version.to_string());
                                }
                                ui.add_space(4.0);
                                ui.label(RichText::new(ar("أول 16 بايت (Magic):")).size(11.0).color(TEXT_MUTED));
                                ui.label(
                                    RichText::new(&tab.meta.header_hex)
                                        .monospace()
                                        .size(10.5)
                                        .color(ACCENT_AMBER),
                                );
                            });
                            ui.add_space(10.0);
                        }

                        card_frame().show(ui, |ui| {
                            ui.label(
                                RichText::new(ar("الملفات الأخيرة"))
                                    .size(13.5)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add_space(6.0);
                            if self.recent_files.is_empty() {
                                ui.label(
                                    RichText::new(ar("لا توجد ملفات بعد"))
                                        .size(12.0)
                                        .color(TEXT_MUTED),
                                );
                            } else {
                                let mut to_open = None;
                                for p in &self.recent_files {
                                    let fname = p
                                        .file_name()
                                        .map(|s| s.to_string_lossy().to_string())
                                        .unwrap_or_else(|| p.to_string_lossy().to_string());
                                    if ui
                                        .selectable_label(false, ar(&fname))
                                        .on_hover_text(p.to_string_lossy())
                                        .clicked()
                                    {
                                        to_open = Some(p.clone());
                                    }
                                }
                                if let Some(p) = to_open {
                                    self.open_path_async(p, ctx);
                                }
                            }
                        });
                    });
                });
        }

        // Main central panel
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_DEEP).inner_margin(egui::Margin::same(10.0)))
            .show(ctx, |ui| {
                if self.tabs.is_empty() {
                    let trigger_open = render_welcome(ui, is_hovering_file, self.dialog_open);
                    if trigger_open {
                        self.open_file_dialog_async(ctx);
                    }
                    return;
                }

                // Tab bar
                let mut close_idx = None;
                ui.horizontal_wrapped(|ui| {
                    for (idx, tab) in self.tabs.iter().enumerate() {
                        let is_active = idx == self.active_tab;
                        let fill = if is_active { BG_CARD_ALT } else { BG_PANEL };
                        let stroke = if is_active {
                            Stroke::new(1.5, ACCENT_BLUE)
                        } else {
                            Stroke::new(1.0, BORDER)
                        };
                        egui::Frame::none()
                            .fill(fill)
                            .stroke(stroke)
                            .rounding(Rounding::same(6.0))
                            .inner_margin(egui::Margin::symmetric(8.0, 4.0))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    status_pill(ui, tab.meta.kind.badge(), kind_color(tab.meta.kind));
                                    let label = if tab.meta.name.len() > 26 {
                                        format!("{}…", &tab.meta.name.chars().take(24).collect::<String>())
                                    } else {
                                        tab.meta.name.clone()
                                    };
                                    if ui
                                        .selectable_label(is_active, RichText::new(ar(&label)).size(12.5))
                                        .on_hover_text(tab.meta.path.to_string_lossy())
                                        .clicked()
                                    {
                                        self.active_tab = idx;
                                    }
                                    if ui.small_button("×").clicked() {
                                        close_idx = Some(idx);
                                    }
                                });
                            });
                    }
                });
                if let Some(i) = close_idx {
                    self.tabs.remove(i);
                    if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
                        self.active_tab = self.tabs.len() - 1;
                    }
                    if self.tabs.is_empty() {
                        return;
                    }
                }

                ui.add_space(6.0);
                let tab = &mut self.tabs[self.active_tab];

                // Mode switcher + search/controls bar
                card_frame().show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        for mode in [
                            ViewMode::Preview,
                            ViewMode::Text,
                            ViewMode::Hex,
                            ViewMode::Strings,
                            ViewMode::Info,
                        ] {
                            let selected = tab.view == mode;
                            if ui
                                .selectable_label(
                                    selected,
                                    RichText::new(ar(mode.label()))
                                        .strong()
                                        .color(if selected { ACCENT_CYAN } else { TEXT_PRIMARY }),
                                )
                                .clicked()
                            {
                                tab.view = mode;
                                if mode == ViewMode::Text && tab.raw_bytes_cache.is_empty() {
                                    tab.load_text_buffer();
                                }
                                if mode == ViewMode::Strings {
                                    tab.ensure_strings_loaded();
                                }
                            }
                        }

                        ui.separator();
                        ui.label(RichText::new(ar("بحث:")).size(12.0).color(TEXT_MUTED));
                        ui.add(
                            egui::TextEdit::singleline(&mut tab.search_query)
                                .desired_width(170.0)
                                .hint_text(ar("ابحث داخل الملف...")),
                        );

                        if matches!(tab.view, ViewMode::Text | ViewMode::Preview)
                            && !tab.raw_bytes_cache.is_empty()
                        {
                            ui.separator();
                            let prev_enc = tab.encoding;
                            egui::ComboBox::from_id_salt("enc_combo")
                                .selected_text(tab.encoding.label())
                                .show_ui(ui, |ui| {
                                    for enc in EncodingChoice::ALL {
                                        ui.selectable_value(&mut tab.encoding, enc, enc.label());
                                    }
                                });
                            if tab.encoding != prev_enc {
                                tab.redecode_text();
                            }
                        }
                    });
                });

                ui.add_space(6.0);

                // View body
                egui::Frame::none()
                    .fill(BG_CARD)
                    .stroke(Stroke::new(1.0, BORDER))
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::same(10.0))
                    .show(ui, |ui| {
                        let available = ui.available_size();
                        ui.set_min_size(vec2(available.x.max(200.0), (available.y - 4.0).max(200.0)));
                        match tab.view {
                            ViewMode::Preview => render_preview(ui, tab),
                            ViewMode::Text => render_text_view(ui, tab),
                            ViewMode::Hex => render_hex_view(ui, tab),
                            ViewMode::Strings => render_strings_view(ui, tab),
                            ViewMode::Info => render_info_view(ui, tab),
                        }
                    });
            });

        // Subtle drag-over overlay
        if is_hovering_file {
            let screen = ctx.screen_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("drop_overlay"),
            ));
            painter.rect_filled(screen, 0.0, Color32::from_rgba_unmultiplied(15, 23, 42, 185));
            painter.rect_stroke(
                screen.shrink(20.0),
                Rounding::same(14.0),
                Stroke::new(3.0, ACCENT_CYAN),
            );
            painter.text(
                screen.center(),
                egui::Align2::CENTER_CENTER,
                ar("أفلت الملف هنا لفتحه فوراً"),
                egui::FontId::proportional(26.0),
                Color32::WHITE,
            );
        }
    }
}

fn render_welcome(ui: &mut egui::Ui, hovering: bool, dialog_open: bool) -> bool {
    let mut clicked = false;
    ui.vertical_centered(|ui| {
        ui.add_space(70.0);
        let border_col = if hovering { ACCENT_CYAN } else { BORDER };
        egui::Frame::none()
            .fill(BG_CARD)
            .stroke(Stroke::new(2.0, border_col))
            .rounding(Rounding::same(16.0))
            .inner_margin(egui::Margin::symmetric(48.0, 40.0))
            .show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("OmniViewRS")
                            .size(34.0)
                            .strong()
                            .color(ACCENT_CYAN),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(ar("عارض الملفات الشامل — افتح أي ملف مهما كانت صيغته"))
                            .size(16.0)
                            .color(TEXT_PRIMARY),
                    );
                    ui.add_space(16.0);
                    ui.horizontal_wrapped(|ui| {
                        for (tag, col) in [
                            (".md", ACCENT_CYAN),
                            (".json", ACCENT_AMBER),
                            (".assets", ACCENT_BLUE),
                            (".bak", ACCENT_PINK),
                            (".csv", ACCENT_GREEN),
                            (".zip/.cbz", Color32::from_rgb(167, 139, 250)),
                            (".png/.jpg", ACCENT_GREEN),
                            (".pdf/.bin/.dll", ACCENT_RED),
                        ] {
                            status_pill(ui, tag, col);
                        }
                    });
                    ui.add_space(24.0);
                    let btn = egui::Button::new(
                        RichText::new(ar("اختيار ملف من الجهاز"))
                            .size(15.0)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(ACCENT_BLUE)
                    .min_size(vec2(220.0, 42.0))
                    .rounding(Rounding::same(8.0));
                    if ui.add_enabled(!dialog_open, btn).clicked() {
                        clicked = true;
                    }
                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(ar("أو اسحب وأفلت أي ملف مباشرة داخل هذه النافذة"))
                            .size(12.5)
                            .color(TEXT_MUTED),
                    );
                });
            });
    });
    clicked
}

fn render_preview(ui: &mut egui::Ui, tab: &mut OpenTab) {
    match tab.meta.kind {
        FileKind::Markdown => {
            if tab.md_blocks.is_empty() && !tab.text_cache.is_empty() {
                tab.md_blocks = parse_markdown(&tab.text_cache);
            }
            let q = tab.search_query.to_lowercase();
            egui::ScrollArea::vertical().show(ui, |ui| {
                for block in &tab.md_blocks {
                    match block {
                        MdBlock::Heading { level, text } => {
                            let size = match level {
                                1 => 24.0,
                                2 => 20.0,
                                3 => 17.0,
                                _ => 15.0,
                            };
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(ar(text))
                                    .size(size)
                                    .strong()
                                    .color(ACCENT_CYAN),
                            );
                        }
                        MdBlock::Bullet { text } => {
                            let col = highlight_color(&q, text, TEXT_PRIMARY);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("•").color(ACCENT_BLUE).strong());
                                ui.label(RichText::new(ar(text)).color(col));
                            });
                        }
                        MdBlock::Numbered { prefix, text } => {
                            let col = highlight_color(&q, text, TEXT_PRIMARY);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(prefix).color(ACCENT_AMBER).strong());
                                ui.label(RichText::new(ar(text)).color(col));
                            });
                        }
                        MdBlock::Quote { text } => {
                            egui::Frame::none()
                                .fill(BG_CARD_ALT)
                                .stroke(Stroke::new(2.0, ACCENT_BLUE))
                                .inner_margin(egui::Margin::symmetric(10.0, 6.0))
                                .rounding(Rounding::same(4.0))
                                .show(ui, |ui| {
                                    ui.label(RichText::new(ar(text)).italics().color(TEXT_MUTED));
                                });
                        }
                        MdBlock::CodeBlock { lang, code } => {
                            egui::Frame::none()
                                .fill(BG_DEEP)
                                .stroke(Stroke::new(1.0, BORDER))
                                .inner_margin(egui::Margin::same(8.0))
                                .rounding(Rounding::same(6.0))
                                .show(ui, |ui| {
                                    if !lang.is_empty() {
                                        ui.label(RichText::new(lang).size(10.5).color(ACCENT_AMBER));
                                    }
                                    let mut code_copy = code.clone();
                                    ui.add(
                                        egui::TextEdit::multiline(&mut code_copy)
                                            .code_editor()
                                            .desired_width(f32::INFINITY)
                                            .interactive(true),
                                    );
                                });
                        }
                        MdBlock::Rule => {
                            ui.separator();
                        }
                        MdBlock::Paragraph { text } => {
                            let col = highlight_color(&q, text, TEXT_PRIMARY);
                            ui.label(RichText::new(ar(text)).color(col));
                        }
                    }
                    ui.add_space(3.0);
                }
            });
        }
        FileKind::Json => {
            ui.horizontal(|ui| {
                if let Some(err) = &tab.json_error {
                    status_pill(ui, "JSON غير صالح", ACCENT_RED);
                    ui.label(RichText::new(err).size(12.0).color(ACCENT_RED));
                } else {
                    status_pill(ui, "JSON صالح", ACCENT_GREEN);
                }
                ui.separator();
                let mut changed = false;
                if ui.selectable_label(!tab.json_minified, ar("منسّق (Pretty)")).clicked() {
                    tab.json_minified = false;
                    changed = true;
                }
                if ui.selectable_label(tab.json_minified, ar("مضغوط (Minify)")).clicked() {
                    tab.json_minified = true;
                    changed = true;
                }
                if changed {
                    tab.redecode_text();
                }
                if ui.button(ar("نسخ")).clicked() {
                    let s = tab.json_pretty.as_deref().unwrap_or(&tab.text_cache);
                    ui.ctx().copy_text(s.to_string());
                }
            });
            ui.add_space(6.0);
            let mut text = tab
                .json_pretty
                .clone()
                .unwrap_or_else(|| tab.text_cache.clone());
            egui::ScrollArea::both().show(ui, |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .code_editor()
                        .desired_width(f32::INFINITY)
                        .desired_rows(28),
                );
            });
        }
        FileKind::Csv | FileKind::Tsv => {
            if tab.csv_rows.is_empty() {
                ui.label(RichText::new(ar("الجدول فارغ.")).color(TEXT_MUTED));
                return;
            }
            ui.label(
                RichText::new(format!(
                    "{} ({} صف — عرض أول 500)",
                    ar("جدول منظم"),
                    tab.csv_rows.len()
                ))
                .size(12.0)
                .color(TEXT_MUTED),
            );
            ui.add_space(4.0);
            let q = tab.search_query.to_lowercase();
            egui::ScrollArea::both().show(ui, |ui| {
                egui::Grid::new("csv_grid")
                    .striped(true)
                    .min_col_width(80.0)
                    .show(ui, |ui| {
                        for (r_idx, row) in tab.csv_rows.iter().enumerate() {
                            if !q.is_empty() && r_idx > 0 && !row.iter().any(|c| c.to_lowercase().contains(&q)) {
                                continue;
                            }
                            for cell in row {
                                let rt = if r_idx == 0 {
                                    RichText::new(ar(cell)).strong().color(ACCENT_CYAN)
                                } else {
                                    RichText::new(ar(cell)).color(TEXT_PRIMARY)
                                };
                                ui.label(rt);
                            }
                            ui.end_row();
                        }
                    });
            });
        }
        FileKind::Image => {
            ui.horizontal(|ui| {
                ui.checkbox(&mut tab.image_fit, ar("ملاءمة للشاشة"));
                if !tab.image_fit {
                    ui.add(egui::Slider::new(&mut tab.image_zoom, 0.1..=4.0).text("Zoom"));
                    if ui.button("100%").clicked() {
                        tab.image_zoom = 1.0;
                    }
                }
                if let Some((w, h)) = tab.image_dims {
                    status_pill(ui, &format!("{} × {}", w, h), ACCENT_GREEN);
                }
            });
            ui.add_space(6.0);
            if let Some(err) = &tab.image_error {
                ui.label(RichText::new(ar(err)).color(ACCENT_RED));
                return;
            }
            if let Some(tex) = &tab.image_tex {
                let avail = ui.available_size();
                let img_size = tex.size_vec2();
                let draw_size = if tab.image_fit {
                    let scale = (avail.x / img_size.x.max(1.0))
                        .min(avail.y / img_size.y.max(1.0))
                        .min(1.0);
                    img_size * scale
                } else {
                    img_size * tab.image_zoom
                };
                egui::ScrollArea::both().show(ui, |ui| {
                    ui.centered_and_justified(|ui| {
                        ui.image((tex.id(), draw_size));
                    });
                });
            } else {
                ui.label(RichText::new(ar("تعذّر عرض الصورة.")).color(TEXT_MUTED));
            }
        }
        FileKind::Archive => {
            if !tab.zip_loaded {
                tab.load_zip();
            }
            ui.label(
                RichText::new(format!(
                    "{}: {} عنصر",
                    ar("محتويات الأرشيف"),
                    tab.zip_entries.len()
                ))
                .color(ACCENT_CYAN)
                .strong(),
            );
            ui.add_space(6.0);
            let q = tab.search_query.to_lowercase();
            let filtered: Vec<&ZipEntry> = tab
                .zip_entries
                .iter()
                .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q))
                .collect();
            egui::ScrollArea::vertical().show(ui, |ui| {
                egui::Grid::new("zip_grid").striped(true).show(ui, |ui| {
                    ui.label(RichText::new(ar("المسار")).strong().color(ACCENT_CYAN));
                    ui.label(RichText::new(ar("الحجم الأصلي")).strong().color(ACCENT_CYAN));
                    ui.label(RichText::new(ar("المضغوط")).strong().color(ACCENT_CYAN));
                    ui.end_row();
                    for e in filtered.iter().take(2000) {
                        let prefix = if e.is_dir { "[DIR] " } else { "" };
                        ui.label(format!("{}{}", prefix, e.name));
                        ui.label(format_bytes(e.uncompressed_size));
                        ui.label(format_bytes(e.compressed_size));
                        ui.end_row();
                    }
                });
            });
        }
        FileKind::UnityAsset | FileKind::UnityBundle => {
            card_frame().show(ui, |ui| {
                ui.label(
                    RichText::new(ar("فاحص ملفات Unity"))
                        .size(18.0)
                        .strong()
                        .color(ACCENT_CYAN),
                );
                ui.add_space(8.0);
                if let Some(u) = &tab.unity_info {
                    kv_row(ui, "نوع الحاوية", &u.container);
                    kv_row(ui, "إصدار المحرك (Unity)", &u.unity_version);
                    kv_row(ui, "إصدار الصيغة", &u.format_version.to_string());
                    kv_row(ui, "ترتيب البايتات", &u.endianness);
                    kv_row(ui, "حجم البيانات", &format_bytes(u.file_size));
                    kv_row(ui, "بداية البيانات (Offset)", &format!("0x{:X}", u.data_offset));
                    ui.add_space(6.0);
                    ui.label(RichText::new(ar(&u.notes)).color(ACCENT_AMBER));
                } else {
                    ui.label(
                        RichText::new(ar(
                            "ملف أصول ثنائي أو مضغوط — يمكنك استخراج النصوص المخفية أو استعراض Hex مباشرة.",
                        ))
                        .color(TEXT_MUTED),
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new(ar("استخراج النصوص المخفية"))
                                    .color(Color32::WHITE)
                                    .strong(),
                            )
                            .fill(ACCENT_BLUE),
                        )
                        .clicked()
                    {
                        tab.view = ViewMode::Strings;
                        tab.ensure_strings_loaded();
                    }
                    if ui.button(ar("فتح في عارض Hex")).clicked() {
                        tab.view = ViewMode::Hex;
                    }
                });
            });
        }
        _ => {
            if tab.raw_bytes_cache.is_empty() {
                tab.load_text_buffer();
            }
            render_text_view(ui, tab);
        }
    }
}

fn render_text_view(ui: &mut egui::Ui, tab: &mut OpenTab) {
    ui.horizontal(|ui| {
        ui.checkbox(&mut tab.show_line_numbers, ar("أرقام الأسطر"));
        ui.checkbox(&mut tab.word_wrap, ar("التفاف النص"));
        if tab.text_truncated {
            status_pill(ui, "عرض أول 16 MB", ACCENT_AMBER);
        }
        if ui.button(ar("نسخ الكل")).clicked() {
            ui.ctx().copy_text(tab.text_cache.clone());
        }
    });
    ui.add_space(4.0);

    let q = tab.search_query.to_lowercase();
    let lines: Vec<&str> = if q.is_empty() {
        tab.text_cache.lines().collect()
    } else {
        tab.text_cache
            .lines()
            .filter(|l| l.to_lowercase().contains(&q))
            .collect()
    };

    if !q.is_empty() {
        ui.label(
            RichText::new(format!("{}: {} سطر", ar("نتائج البحث"), lines.len()))
                .size(11.5)
                .color(ACCENT_GREEN),
        );
    }

    let row_height = 17.0;
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show_rows(ui, row_height, lines.len().max(1), |ui, row_range| {
            for idx in row_range {
                if let Some(line) = lines.get(idx) {
                    ui.horizontal(|ui| {
                        if tab.show_line_numbers {
                            ui.label(
                                RichText::new(format!("{:>6}", idx + 1))
                                    .monospace()
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                        if tab.word_wrap {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(*line).monospace().size(12.5).color(TEXT_PRIMARY),
                                )
                                .wrap()
                                .selectable(true),
                            );
                        } else {
                            ui.label(
                                RichText::new(*line).monospace().size(12.5).color(TEXT_PRIMARY),
                            );
                        }
                    });
                }
            }
        });
}

fn render_hex_view(ui: &mut egui::Ui, tab: &mut OpenTab) {
    let total_rows = ((tab.meta.size + 15) / 16) as usize;
    ui.horizontal(|ui| {
        ui.label(RichText::new(ar("الانتقال لعنوان (Hex):")).size(12.0).color(TEXT_MUTED));
        ui.add(egui::TextEdit::singleline(&mut tab.hex_jump_input).desired_width(110.0));
        if ui.button(ar("انتقال")).clicked() {
            let cleaned = tab.hex_jump_input.trim().trim_start_matches("0x").trim_start_matches("0X");
            if let Ok(off) = u64::from_str_radix(cleaned, 16) {
                let row = (off / 16) as usize;
                tab.ensure_hex_window(row.min(total_rows.saturating_sub(1)), 64);
            }
        }
        status_pill(ui, &format!("{} صف (16 بايت)", total_rows), ACCENT_CYAN);
    });
    if let Some(err) = &tab.hex_error {
        ui.label(RichText::new(err).color(ACCENT_RED));
        return;
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new("Offset      | 00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F | ASCII")
            .monospace()
            .size(11.5)
            .color(ACCENT_AMBER),
    );
    ui.separator();

    let row_height = 17.0;
    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show_rows(ui, row_height, total_rows.max(1), |ui, row_range| {
            let needed = row_range.end.saturating_sub(row_range.start) + 4;
            tab.ensure_hex_window(row_range.start, needed);
            for row_idx in row_range {
                if row_idx >= tab.hex_cache_start {
                    let local = row_idx - tab.hex_cache_start;
                    if let Some(r) = tab.hex_cache_rows.get(local) {
                        ui.label(
                            RichText::new(format!("0x{:08X}  | {}| {}", r.offset, r.hex, r.ascii))
                                .monospace()
                                .size(12.0)
                                .color(TEXT_PRIMARY),
                        );
                    }
                }
            }
        });
}

fn render_strings_view(ui: &mut egui::Ui, tab: &mut OpenTab) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(ar("الحد الأدنى للطول:")).size(12.0).color(TEXT_MUTED));
        let mut reload = false;
        reload |= ui
            .add(egui::DragValue::new(&mut tab.strings_min_len).range(3..=64))
            .changed();
        reload |= ui.checkbox(&mut tab.strings_utf16, "UTF-16LE").changed();
        if ui.button(ar("إعادة فحص")).clicked() || reload {
            tab.strings_loaded = false;
            tab.ensure_strings_loaded();
        }
        status_pill(
            ui,
            &format!("{} نص", tab.strings_cache.len()),
            ACCENT_GREEN,
        );
        if ui.button(ar("نسخ الكل")).clicked() {
            let all = tab
                .strings_cache
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            ui.ctx().copy_text(all);
        }
    });
    ui.add_space(4.0);

    let q = tab.search_query.to_lowercase();
    let filtered: Vec<&ExtractedString> = tab
        .strings_cache
        .iter()
        .filter(|s| q.is_empty() || s.text.to_lowercase().contains(&q))
        .collect();

    let row_height = 18.0;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, row_height, filtered.len().max(1), |ui, row_range| {
            for idx in row_range {
                if let Some(s) = filtered.get(idx) {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("0x{:06X}", s.offset))
                                .monospace()
                                .size(11.5)
                                .color(ACCENT_AMBER),
                        );
                        status_pill(
                            ui,
                            s.kind,
                            if s.kind == "UTF16" { ACCENT_CYAN } else { ACCENT_BLUE },
                        );
                        ui.label(RichText::new(&s.text).color(TEXT_PRIMARY).size(12.5));
                    });
                }
            }
        });
}

fn render_info_view(ui: &mut egui::Ui, tab: &mut OpenTab) {
    egui::ScrollArea::vertical().show(ui, |ui| {
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(ar("تقرير فحص الملف"))
                    .size(16.0)
                    .strong()
                    .color(ACCENT_CYAN),
            );
            ui.add_space(8.0);
            kv_row(ui, "المسار الكامل", &tab.meta.path.to_string_lossy());
            kv_row(ui, "الاسم", &tab.meta.name);
            kv_row(ui, "الامتداد", &tab.meta.extension);
            kv_row(
                ui,
                "الحجم الدقيق",
                &format!("{} ({} bytes)", format_bytes(tab.meta.size), tab.meta.size),
            );
            kv_row(ui, "النوع المكتشف", tab.meta.kind.label_ar());
            kv_row(ui, "سبب الكشف", &tab.meta.detected_note);
            kv_row(ui, "الترميز المقترح", tab.meta.suggested_encoding.label());
            kv_row(ui, "Magic Header (16B)", &tab.meta.header_hex);
        });
        ui.add_space(10.0);
        card_frame().show(ui, |ui| {
            ui.label(
                RichText::new(ar("معاينة أول 128 بايت"))
                    .size(14.0)
                    .strong()
                    .color(ACCENT_AMBER),
            );
            ui.add_space(6.0);
            if let Ok(rows) = read_hex_window(&tab.meta.path, 0, 8) {
                for r in rows {
                    ui.label(
                        RichText::new(format!("0x{:08X}  | {}| {}", r.offset, r.hex, r.ascii))
                            .monospace()
                            .size(12.0)
                            .color(TEXT_PRIMARY),
                    );
                }
            }
        });
    });
}

fn kv_row(ui: &mut egui::Ui, k: &str, v: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(ar(&format!("{}:", k))).size(12.0).color(TEXT_MUTED));
        ui.label(RichText::new(ar(v)).size(12.0).strong().color(TEXT_PRIMARY));
    });
}

fn highlight_color(query_lower: &str, text: &str, default: Color32) -> Color32 {
    if !query_lower.is_empty() && text.to_lowercase().contains(query_lower) {
        ACCENT_AMBER
    } else {
        default
    }
}

fn load_app_icon() -> Option<egui::IconData> {
    let png_bytes = include_bytes!("../assets/icon_64.png");
    let img = image::load_from_memory(png_bytes).ok()?.to_rgba8();
    let (width, height) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

fn main() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("OmniViewRS v1.3 — Universal File Viewer")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([760.0, 520.0])
        .with_drag_and_drop(true);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "OmniViewRS",
        options,
        Box::new(|cc| {
            theme::apply_theme(&cc.egui_ctx);
            Ok(Box::new(OmniViewApp::default()))
        }),
    )
}
