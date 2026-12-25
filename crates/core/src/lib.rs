pub mod encoding;
pub mod inspect;

pub use encoding::{decode_bytes, EncodingChoice};
pub use inspect::{
    extract_strings, parse_csv, parse_markdown, parse_unity_info, read_hex_window, read_zip_entries,
    ExtractedString, HexRow, MdBlock, UnityInfo, ZipEntry,
};

use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    Markdown,
    Json,
    Csv,
    Tsv,
    Xml,
    Html,
    Code,
    Text,
    Image,
    Archive,
    UnityAsset,
    UnityBundle,
    Pdf,
    Sqlite,
    Executable,
    Binary,
}

impl FileKind {
    pub fn label_ar(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown (مستند منسّق)",
            Self::Json => "JSON (بيانات منظمة)",
            Self::Csv => "CSV (جدول)",
            Self::Tsv => "TSV (جدول)",
            Self::Xml => "XML",
            Self::Html => "HTML",
            Self::Code => "كود برمجي",
            Self::Text => "نص",
            Self::Image => "صورة",
            Self::Archive => "أرشيف مضغوط (ZIP)",
            Self::UnityAsset => "ملف Unity (.assets)",
            Self::UnityBundle => "حزمة Unity (UnityFS)",
            Self::Pdf => "PDF",
            Self::Sqlite => "قاعدة بيانات SQLite",
            Self::Executable => "ملف تنفيذي (EXE/DLL/PE)",
            Self::Binary => "ملف ثنائي (Binary)",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            Self::Markdown => "MD",
            Self::Json => "JSON",
            Self::Csv => "CSV",
            Self::Tsv => "TSV",
            Self::Xml => "XML",
            Self::Html => "HTML",
            Self::Code => "CODE",
            Self::Text => "TXT",
            Self::Image => "IMG",
            Self::Archive => "ZIP",
            Self::UnityAsset => "UNITY",
            Self::UnityBundle => "UFS",
            Self::Pdf => "PDF",
            Self::Sqlite => "DB",
            Self::Executable => "PE",
            Self::Binary => "BIN",
        }
    }

    pub fn is_text_like(self) -> bool {
        matches!(
            self,
            Self::Markdown
                | Self::Json
                | Self::Csv
                | Self::Tsv
                | Self::Xml
                | Self::Html
                | Self::Code
                | Self::Text
        )
    }
}

#[derive(Debug, Clone)]
pub struct FileMeta {
    pub path: PathBuf,
    pub name: String,
    pub extension: String,
    pub size: u64,
    pub kind: FileKind,
    pub detected_note: String,
    pub header_hex: String,
    pub is_likely_text: bool,
    pub suggested_encoding: EncodingChoice,
    pub unity_info: Option<UnityInfo>,
}

pub fn inspect_file(path: &Path) -> anyhow::Result<FileMeta> {
    let meta = fs::metadata(path)?;
    let size = meta.len();
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let extension = path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    let mut head = vec![0u8; 4096.min(size as usize)];
    if !head.is_empty() {
        let mut f = File::open(path)?;
        let n = f.read(&mut head)?;
        head.truncate(n);
    }

    let header_hex = head
        .iter()
        .take(16)
        .map(|b| format!("{:02X}", b))
        .collect::<Vec<_>>()
        .join(" ");

    let (kind, detected_note) = detect_kind(&extension, &head, size);
    let suggested_encoding = encoding::detect_encoding(&head);
    let is_likely_text = kind.is_text_like() || looks_like_text(&head);
    let unity_info = if matches!(kind, FileKind::UnityAsset | FileKind::UnityBundle) {
        parse_unity_info(path).ok().flatten()
    } else {
        None
    };

    Ok(FileMeta {
        path: path.to_path_buf(),
        name,
        extension,
        size,
        kind,
        detected_note,
        header_hex,
        is_likely_text,
        suggested_encoding,
        unity_info,
    })
}

fn detect_kind(ext: &str, head: &[u8], size: u64) -> (FileKind, String) {
    // 1. Magic-byte detection first (crucial for .bak, .dat, .bin, extensionless files)
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        return (FileKind::Image, "تم الكشف بالبصمة: PNG".into());
    }
    if head.starts_with(b"\xFF\xD8\xFF") {
        return (FileKind::Image, "تم الكشف بالبصمة: JPEG".into());
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return (FileKind::Image, "تم الكشف بالبصمة: GIF".into());
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return (FileKind::Image, "تم الكشف بالبصمة: WebP".into());
    }
    if head.starts_with(b"BM") && matches!(ext, "bmp" | "bak" | "dat" | "bin" | "") {
        if head.len() >= 6 {
            let bmp_size = u32::from_le_bytes([head[2], head[3], head[4], head[5]]) as u64;
            if bmp_size == size {
                return (FileKind::Image, "تم الكشف بالبصمة: BMP".into());
            }
        }
    }
    if head.starts_with(b"\x00\x00\x01\x00") && ext == "ico" {
        return (FileKind::Image, "أيقونة ICO".into());
    }
    if head.starts_with(b"%PDF-") {
        return (FileKind::Pdf, "تم الكشف بالبصمة: مستند PDF".into());
    }
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") || head.starts_with(b"PK\x07\x08") {
        let note = match ext {
            "docx" => "مستند Word (حاوية ZIP)",
            "xlsx" => "جدول Excel (حاوية ZIP)",
            "pptx" => "عرض PowerPoint (حاوية ZIP)",
            "apk" => "حزمة Android APK (حاوية ZIP)",
            "jar" => "حزمة Java JAR (حاوية ZIP)",
            "cbz" => "مانجا/كتاب CBZ (حاوية ZIP)",
            "epub" => "كتاب إلكتروني EPUB (حاوية ZIP)",
            _ => "تم الكشف بالبصمة: أرشيف ZIP",
        };
        return (FileKind::Archive, note.into());
    }
    if head.starts_with(b"SQLite format 3\0") {
        return (FileKind::Sqlite, "تم الكشف بالبصمة: SQLite 3".into());
    }
    if head.starts_with(b"UnityFS\0") || head.starts_with(b"UnityWeb\0") || head.starts_with(b"UnityRaw\0") {
        return (FileKind::UnityBundle, "تم الكشف بالبصمة: Unity AssetBundle".into());
    }
    if head.starts_with(b"MZ") && (matches!(ext, "exe" | "dll" | "sys" | "ocx" | "scr" | "asi") || head.len() > 64) {
        if matches!(ext, "exe" | "dll" | "sys" | "ocx" | "scr" | "asi") {
            return (FileKind::Executable, "ملف تنفيذي Windows PE".into());
        }
        if head.len() >= 0x40 {
            let pe_off = u32::from_le_bytes([head[0x3c], head[0x3d], head[0x3e], head[0x3f]]) as usize;
            if pe_off + 4 <= head.len() && &head[pe_off..pe_off + 4] == b"PE\0\0" {
                return (FileKind::Executable, "تم الكشف بالبصمة: Windows PE".into());
            }
        }
    }
    if head.starts_with(b"\x7FELF") {
        return (FileKind::Executable, "تم الكشف بالبصمة: Linux ELF".into());
    }
    if head.starts_with(b"\x1F\x8B") {
        return (FileKind::Binary, "ملف مضغوط GZip (.gz)".into());
    }
    if head.starts_with(b"Rar!\x1A\x07") {
        return (FileKind::Binary, "أرشيف RAR (عرض Hex/Strings)".into());
    }
    if head.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return (FileKind::Binary, "أرشيف 7-Zip (عرض Hex/Strings)".into());
    }

    // 2. Extension detection
    match ext {
        "md" | "markdown" | "mdown" => return (FileKind::Markdown, "مستند Markdown".into()),
        "json" | "jsonc" | "jsonl" => return (FileKind::Json, "ملف JSON".into()),
        "csv" => return (FileKind::Csv, "ملف جدول CSV".into()),
        "tsv" => return (FileKind::Tsv, "ملف جدول TSV".into()),
        "xml" | "xaml" | "csproj" | "svg" | "resx" | "plist" => {
            return (FileKind::Xml, "ملف XML".into())
        }
        "html" | "htm" => return (FileKind::Html, "صفحة HTML".into()),
        "assets" | "ress" | "sharedassets" => {
            return (FileKind::UnityAsset, "ملف أصول Unity (.assets)".into())
        }
        "bundle" | "unity3d" => {
            return (FileKind::UnityBundle, "حزمة Unity Bundle".into())
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => {
            return (FileKind::Image, "ملف صورة".into())
        }
        "pdf" => return (FileKind::Pdf, "مستند PDF".into()),
        "rs" | "py" | "js" | "ts" | "jsx" | "tsx" | "c" | "h" | "cpp" | "hpp" | "cs" | "java"
        | "go" | "php" | "rb" | "sh" | "ps1" | "bat" | "cmd" | "sql" | "lua" | "css" | "scss" => {
            return (FileKind::Code, format!("ملف كود (.{})", ext))
        }
        "txt" | "log" | "ini" | "cfg" | "conf" | "toml" | "yaml" | "yml" | "env" | "gitignore"
        | "srt" | "vtt" | "ass" | "nfo" | "me" | "license" => {
            return (FileKind::Text, format!("ملف نصي (.{})", ext))
        }
        _ => {}
    }

    // 3. Content heuristics (great for .bak, .old, .tmp, extensionless files!)
    if head.is_empty() {
        return (FileKind::Text, "ملف فارغ".into());
    }
    if looks_like_unity_serialized(head, size) {
        return (FileKind::UnityAsset, "يبدو كملف Unity SerializedFile".into());
    }
    if looks_like_text(head) {
        let trimmed = strip_bom(head).trim_ascii_start();
        if trimmed.starts_with(b"{") || trimmed.starts_with(b"[") {
            return (FileKind::Json, "تم الكشف من المحتوى: JSON".into());
        }
        if trimmed.starts_with(b"<?xml") {
            return (FileKind::Xml, "تم الكشف من المحتوى: XML".into());
        }
        if trimmed.starts_with(b"<!DOCTYPE html") || trimmed.starts_with(b"<html") {
            return (FileKind::Html, "تم الكشف من المحتوى: HTML".into());
        }
        if ext == "bak" || ext == "old" || ext == "tmp" {
            return (FileKind::Text, "ملف نسخة احتياطية نصي".into());
        }
        return (FileKind::Text, "تم الكشف من المحتوى: نص مقروء".into());
    }

    if ext == "bak" || ext == "old" || ext == "tmp" {
        return (FileKind::Binary, "نسخة احتياطية ثنائية (عرض Hex/Strings)".into());
    }
    (FileKind::Binary, "ملف ثنائي / صيغة غير قياسية".into())
}

fn strip_bom(bytes: &[u8]) -> &[u8] {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        bytes
    }
}

pub fn looks_like_text(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    let sample = &bytes[..bytes.len().min(2048)];
    let mut nul_count = 0usize;
    let mut ctrl_count = 0usize;
    for &b in sample {
        if b == 0 {
            nul_count += 1;
        } else if b < 0x09 || (b > 0x0D && b < 0x20) {
            ctrl_count += 1;
        }
    }
    if nul_count > 0 {
        return false;
    }
    (ctrl_count as f32) / (sample.len() as f32) < 0.05
}

fn looks_like_unity_serialized(head: &[u8], file_size: u64) -> bool {
    if head.len() < 20 || file_size < 20 {
        return false;
    }
    let meta_size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
    let fsize = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as u64;
    let version = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
    let data_offset = u32::from_be_bytes([head[12], head[13], head[14], head[15]]) as u64;
    (5..=25).contains(&version)
        && fsize == file_size
        && meta_size > 0
        && meta_size < file_size
        && data_offset <= file_size
}

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.2} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{} B", bytes)
    }
}

pub fn open_in_default_app(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = Command::new("cmd")
            .args(["/C", "start", "", &path.to_string_lossy()])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn reveal_in_explorer(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let arg = format!("/select,{}", path.to_string_lossy());
        let _ = Command::new("explorer.exe").arg(arg).spawn();
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(parent) = path.parent() {
            let _ = Command::new("xdg-open").arg(parent).spawn();
        }
    }
}
