use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone)]
pub struct HexRow {
    pub offset: u64,
    pub hex: String,
    pub ascii: String,
}

/// Reads a slice of 16-byte hex rows directly from disk (fast even on huge multi-GB files).
pub fn read_hex_window(path: &Path, start_row: usize, row_count: usize) -> anyhow::Result<Vec<HexRow>> {
    let mut f = File::open(path)?;
    let start_offset = (start_row as u64).saturating_mul(16);
    f.seek(SeekFrom::Start(start_offset))?;

    let to_read = row_count.saturating_mul(16);
    let mut buf = vec![0u8; to_read];
    let n = read_full_or_eof(&mut f, &mut buf)?;
    buf.truncate(n);

    let mut rows = Vec::with_capacity((n + 15) / 16);
    for (i, chunk) in buf.chunks(16).enumerate() {
        let mut hex = String::with_capacity(48);
        let mut ascii = String::with_capacity(16);
        for j in 0..16 {
            if j == 8 {
                hex.push(' ');
            }
            if let Some(&b) = chunk.get(j) {
                use std::fmt::Write;
                let _ = write!(&mut hex, "{:02X} ", b);
                if (0x20..=0x7E).contains(&b) {
                    ascii.push(b as char);
                } else {
                    ascii.push('.');
                }
            } else {
                hex.push_str("   ");
                ascii.push(' ');
            }
        }
        rows.push(HexRow {
            offset: start_offset + (i as u64) * 16,
            hex,
            ascii,
        });
    }
    Ok(rows)
}

fn read_full_or_eof(f: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        match f.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(total)
}

#[derive(Debug, Clone)]
pub struct ExtractedString {
    pub offset: u64,
    pub kind: &'static str,
    pub text: String,
}

/// Extracts readable ASCII and UTF-16LE strings from the first `scan_limit_bytes` of any file.
pub fn extract_strings(
    path: &Path,
    min_len: usize,
    max_results: usize,
    include_utf16: bool,
    scan_limit_bytes: usize,
) -> anyhow::Result<Vec<ExtractedString>> {
    let mut f = File::open(path)?;
    let mut buf = vec![0u8; scan_limit_bytes];
    let n = read_full_or_eof(&mut f, &mut buf)?;
    buf.truncate(n);

    let min_l = min_len.max(3);
    let mut out = Vec::new();

    // ASCII scan
    let mut i = 0;
    while i < buf.len() && out.len() < max_results {
        if (0x20..=0x7E).contains(&buf[i]) || buf[i] == b'\t' {
            let start = i;
            while i < buf.len() && ((0x20..=0x7E).contains(&buf[i]) || buf[i] == b'\t') {
                i += 1;
            }
            if i - start >= min_l {
                if let Ok(s) = std::str::from_utf8(&buf[start..i]) {
                    out.push(ExtractedString {
                        offset: start as u64,
                        kind: "ASCII",
                        text: s.to_string(),
                    });
                }
            }
        } else {
            i += 1;
        }
    }

    // UTF-16LE scan (basic printable ASCII + Arabic range 0x0600..=0x06FF)
    if include_utf16 && out.len() < max_results {
        let mut j = 0;
        while j + 1 < buf.len() && out.len() < max_results {
            let ch = u16::from_le_bytes([buf[j], buf[j + 1]]);
            if is_readable_utf16(ch) {
                let start = j;
                let mut units = Vec::new();
                while j + 1 < buf.len() {
                    let c = u16::from_le_bytes([buf[j], buf[j + 1]]);
                    if is_readable_utf16(c) {
                        units.push(c);
                        j += 2;
                    } else {
                        break;
                    }
                }
                if units.len() >= min_l {
                    let text = String::from_utf16_lossy(&units);
                    out.push(ExtractedString {
                        offset: start as u64,
                        kind: "UTF16",
                        text,
                    });
                }
            } else {
                j += 2;
            }
        }
    }

    Ok(out)
}

fn is_readable_utf16(c: u16) -> bool {
    (0x20..=0x7E).contains(&c) || (0x0600..=0x06FF).contains(&c)
}

#[derive(Debug, Clone)]
pub struct UnityInfo {
    pub container: String,
    pub format_version: u32,
    pub unity_version: String,
    pub metadata_size: u64,
    pub file_size: u64,
    pub data_offset: u64,
    pub endianness: String,
    pub notes: String,
}

/// Parses basic Unity SerializedFile (.assets) or AssetBundle (UnityFS/UnityWeb) header.
pub fn parse_unity_info(path: &Path) -> anyhow::Result<Option<UnityInfo>> {
    let mut f = File::open(path)?;
    let total_len = f.metadata()?.len();
    let mut head = vec![0u8; 512.min(total_len as usize)];
    let n = read_full_or_eof(&mut f, &mut head)?;
    head.truncate(n);
    if head.len() < 20 {
        return Ok(None);
    }

    // AssetBundle (UnityFS / UnityWeb / UnityRaw)
    if head.starts_with(b"UnityFS\0")
        || head.starts_with(b"UnityWeb\0")
        || head.starts_with(b"UnityRaw\0")
    {
        let mut idx = 0;
        let container = read_cstr(&head, &mut idx);
        let format_version = read_be_u32(&head, &mut idx).unwrap_or(0);
        let player_ver = read_cstr(&head, &mut idx);
        let engine_ver = read_cstr(&head, &mut idx);
        let declared_size = read_be_u64(&head, &mut idx).unwrap_or(total_len);
        return Ok(Some(UnityInfo {
            container,
            format_version,
            unity_version: if engine_ver.is_empty() {
                player_ver
            } else {
                engine_ver
            },
            metadata_size: 0,
            file_size: declared_size,
            data_offset: idx as u64,
            endianness: "Big-Endian".into(),
            notes: "يمكنك استعراض النصوص المخفية من تبويب (نصوص) أو فحص البايتات من (هيكس)".into(),
        }));
    }

    // SerializedFile (.assets)
    let mut metadata_size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as u64;
    let mut file_size = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as u64;
    let format_version = u32::from_be_bytes([head[8], head[9], head[10], head[11]]);
    let mut data_offset = u32::from_be_bytes([head[12], head[13], head[14], head[15]]) as u64;
    let mut endian_byte = head[16];
    let mut idx = 20usize;

    // Unity format v22+ uses 64-bit header fields after version/padding
    if format_version >= 22 && head.len() >= 48 {
        metadata_size = u32::from_be_bytes([head[20], head[21], head[22], head[23]]) as u64;
        file_size = u64::from_be_bytes([
            head[24], head[25], head[26], head[27], head[28], head[29], head[30], head[31],
        ]);
        data_offset = u64::from_be_bytes([
            head[32], head[33], head[34], head[35], head[36], head[37], head[38], head[39],
        ]);
        endian_byte = head[16];
        idx = 48;
    }

    let mut unity_version = String::from("غير محدد");
    if format_version >= 7 && idx < head.len() {
        let end_meta = (data_offset as usize).min(total_len as usize);
        if end_meta > idx && end_meta <= 4096 {
            let mut m = vec![0u8; end_meta - idx];
            f.seek(SeekFrom::Start(idx as u64))?;
            if let Ok(read_n) = read_full_or_eof(&mut f, &mut m) {
                m.truncate(read_n);
                let mut pos = 0;
                let s = read_cstr(&m, &mut pos);
                if !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_graphic()) {
                    unity_version = s;
                }
            }
        } else if idx < head.len() {
            let mut pos = idx;
            let s = read_cstr(&head, &mut pos);
            if !s.is_empty() && s.len() <= 32 && s.chars().all(|c| c.is_ascii_graphic()) {
                unity_version = s;
            }
        }
    }

    if !(1..=30).contains(&format_version) {
        return Ok(None);
    }

    Ok(Some(UnityInfo {
        container: "SerializedFile (.assets)".into(),
        format_version,
        unity_version,
        metadata_size,
        file_size,
        data_offset,
        endianness: if endian_byte == 0 {
            "Little-Endian".into()
        } else {
            "Big-Endian".into()
        },
        notes: "لعرض النصوص داخل ملف اللعبة افتح تبويب (نصوص)، وللفحص الثنائي افتح (هيكس)".into(),
    }))
}

fn read_cstr(buf: &[u8], idx: &mut usize) -> String {
    let start = *idx;
    while *idx < buf.len() && buf[*idx] != 0 {
        *idx += 1;
    }
    let s = String::from_utf8_lossy(&buf[start..*idx]).into_owned();
    if *idx < buf.len() {
        *idx += 1;
    }
    s
}

fn read_be_u32(buf: &[u8], idx: &mut usize) -> Option<u32> {
    if *idx + 4 > buf.len() {
        return None;
    }
    let v = u32::from_be_bytes([buf[*idx], buf[*idx + 1], buf[*idx + 2], buf[*idx + 3]]);
    *idx += 4;
    Some(v)
}

fn read_be_u64(buf: &[u8], idx: &mut usize) -> Option<u64> {
    if *idx + 8 > buf.len() {
        return None;
    }
    let v = u64::from_be_bytes([
        buf[*idx],
        buf[*idx + 1],
        buf[*idx + 2],
        buf[*idx + 3],
        buf[*idx + 4],
        buf[*idx + 5],
        buf[*idx + 6],
        buf[*idx + 7],
    ]);
    *idx += 8;
    Some(v)
}

#[derive(Debug, Clone)]
pub struct ZipEntry {
    pub name: String,
    pub compressed_size: u64,
    pub uncompressed_size: u64,
    pub method: u16,
    pub is_dir: bool,
}

/// Minimal pure-Rust ZIP central directory reader (no external zip/flate2 crate required).
pub fn read_zip_entries(path: &Path, max_entries: usize) -> anyhow::Result<Vec<ZipEntry>> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    if file_len < 22 {
        return Ok(Vec::new());
    }

    let search_len = file_len.min(65557) as usize;
    f.seek(SeekFrom::Start(file_len - search_len as u64))?;
    let mut tail = vec![0u8; search_len];
    let n = read_full_or_eof(&mut f, &mut tail)?;
    tail.truncate(n);

    // Search backwards for EOCD signature PK\x05\x06
    let mut eocd_pos = None;
    for i in (0..=tail.len().saturating_sub(22)).rev() {
        if tail[i..i + 4] == [0x50, 0x4B, 0x05, 0x06] {
            eocd_pos = Some(i);
            break;
        }
    }
    let Some(pos) = eocd_pos else {
        return Ok(Vec::new());
    };

    let cd_size = u32::from_le_bytes([tail[pos + 12], tail[pos + 13], tail[pos + 14], tail[pos + 15]]) as u64;
    let cd_offset = u32::from_le_bytes([tail[pos + 16], tail[pos + 17], tail[pos + 18], tail[pos + 19]]) as u64;
    let total_entries = u16::from_le_bytes([tail[pos + 10], tail[pos + 11]]) as usize;

    if cd_offset >= file_len {
        return Ok(Vec::new());
    }

    let read_size = cd_size.min(file_len - cd_offset).min(16 * 1024 * 1024) as usize;
    f.seek(SeekFrom::Start(cd_offset))?;
    let mut cd = vec![0u8; read_size];
    let cd_n = read_full_or_eof(&mut f, &mut cd)?;
    cd.truncate(cd_n);

    let mut entries = Vec::new();
    let mut cur = 0usize;
    while cur + 46 <= cd.len() && entries.len() < max_entries && entries.len() < total_entries {
        if cd[cur..cur + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes([cd[cur + 10], cd[cur + 11]]);
        let compressed_size =
            u32::from_le_bytes([cd[cur + 20], cd[cur + 21], cd[cur + 22], cd[cur + 23]]) as u64;
        let uncompressed_size =
            u32::from_le_bytes([cd[cur + 24], cd[cur + 25], cd[cur + 26], cd[cur + 27]]) as u64;
        let name_len = u16::from_le_bytes([cd[cur + 28], cd[cur + 29]]) as usize;
        let extra_len = u16::from_le_bytes([cd[cur + 30], cd[cur + 31]]) as usize;
        let comment_len = u16::from_le_bytes([cd[cur + 32], cd[cur + 33]]) as usize;

        if cur + 46 + name_len > cd.len() {
            break;
        }
        let name = String::from_utf8_lossy(&cd[cur + 46..cur + 46 + name_len]).into_owned();
        let is_dir = name.ends_with('/');
        entries.push(ZipEntry {
            name,
            compressed_size,
            uncompressed_size,
            method,
            is_dir,
        });
        cur += 46 + name_len + extra_len + comment_len;
    }

    Ok(entries)
}

#[derive(Debug, Clone)]
pub enum MdBlock {
    Heading { level: u8, text: String },
    Bullet { text: String },
    Numbered { prefix: String, text: String },
    Quote { text: String },
    CodeBlock { lang: String, code: String },
    Rule,
    Paragraph { text: String },
}

pub fn parse_markdown(input: &str) -> Vec<MdBlock> {
    let mut blocks = Vec::new();
    let mut in_code = false;
    let mut code_lang = String::new();
    let mut code_buf = Vec::<String>::new();

    for line in input.lines() {
        let trimmed = line.trim_end();
        if let Some(rest) = trimmed.strip_prefix("```") {
            if in_code {
                blocks.push(MdBlock::CodeBlock {
                    lang: std::mem::take(&mut code_lang),
                    code: code_buf.join("\n"),
                });
                code_buf.clear();
                in_code = false;
            } else {
                in_code = true;
                code_lang = rest.trim().to_string();
            }
            continue;
        }
        if in_code {
            code_buf.push(line.to_string());
            continue;
        }
        let t = trimmed.trim();
        if t.is_empty() {
            continue;
        }
        if t == "---" || t == "***" || t == "___" {
            blocks.push(MdBlock::Rule);
            continue;
        }
        if let Some(h) = t.strip_prefix("#### ") {
            blocks.push(MdBlock::Heading { level: 4, text: h.to_string() });
            continue;
        }
        if let Some(h) = t.strip_prefix("### ") {
            blocks.push(MdBlock::Heading { level: 3, text: h.to_string() });
            continue;
        }
        if let Some(h) = t.strip_prefix("## ") {
            blocks.push(MdBlock::Heading { level: 2, text: h.to_string() });
            continue;
        }
        if let Some(h) = t.strip_prefix("# ") {
            blocks.push(MdBlock::Heading { level: 1, text: h.to_string() });
            continue;
        }
        if let Some(q) = t.strip_prefix("> ") {
            blocks.push(MdBlock::Quote { text: q.to_string() });
            continue;
        }
        if let Some(b) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            blocks.push(MdBlock::Bullet { text: b.to_string() });
            continue;
        }
        if let Some(dot_idx) = t.find(". ") {
            if dot_idx > 0 && dot_idx <= 4 && t[..dot_idx].chars().all(|c| c.is_ascii_digit()) {
                blocks.push(MdBlock::Numbered {
                    prefix: format!("{}.", &t[..dot_idx]),
                    text: t[dot_idx + 2..].to_string(),
                });
                continue;
            }
        }
        blocks.push(MdBlock::Paragraph { text: t.to_string() });
    }

    if in_code {
        blocks.push(MdBlock::CodeBlock {
            lang: code_lang,
            code: code_buf.join("\n"),
        });
    }

    blocks
}

pub fn parse_csv(input: &str, delim: char, max_rows: usize) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    for line in input.lines().take(max_rows) {
        let mut row = Vec::new();
        let mut field = String::new();
        let mut in_quotes = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                if in_quotes && chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    in_quotes = !in_quotes;
                }
            } else if c == delim && !in_quotes {
                row.push(std::mem::take(&mut field));
            } else {
                field.push(c);
            }
        }
        row.push(field);
        rows.push(row);
    }
    rows
}
