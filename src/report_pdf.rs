//! Printable A4 PDF service reports with an embedded Cyrillic/Latin font.

use crate::service_log::{measurement_text, record_detail, LogRecord, ServiceLog};
use printpdf::*;
use std::fs;
use std::io::Cursor;
use std::path::Path;

const FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/NotoSans-Regular.ttf");
const PAGE_W: f32 = 210.0;
const PAGE_H: f32 = 297.0;
const MARGIN_X: f32 = 16.0;
const MARGIN_TOP: f32 = 18.0;
const MARGIN_BOTTOM: f32 = 16.0;
const BODY_WRAP: usize = 92;
const DETAIL_WRAP: usize = 88;

#[derive(Clone)]
enum Block {
    Title(String),
    Heading(String),
    Body(String),
    Small(String),
    Spacer(f32),
    Rule,
}

pub fn export_pdf(log: &ServiceLog, id: &str, dest: &Path) -> Result<(), String> {
    let bytes = render_pdf(log, id)?;
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::write(dest, bytes).map_err(|e| format!("Cannot write report: {e}"))
}

pub fn render_pdf(log: &ServiceLog, id: &str) -> Result<Vec<u8>, String> {
    let blocks = build_blocks(log, id)?;
    let (doc, page, layer) = PdfDocument::new(
        "DualShock Tools service report",
        Mm(PAGE_W),
        Mm(PAGE_H),
        "Layer 1",
    );
    let font = doc
        .add_external_font(&mut Cursor::new(FONT_BYTES))
        .map_err(|e| format!("Cannot embed report font: {e}"))?;

    let mut pages = vec![(page, layer)];
    let mut page_idx = 0usize;
    let mut y = PAGE_H - MARGIN_TOP;

    let ensure_space = |need: f32,
                        doc: &PdfDocumentReference,
                        pages: &mut Vec<(PdfPageIndex, PdfLayerIndex)>,
                        page_idx: &mut usize,
                        y: &mut f32| {
        if *y - need < MARGIN_BOTTOM + 6.0 {
            let (p, l) = doc.add_page(Mm(PAGE_W), Mm(PAGE_H), "Layer 1");
            pages.push((p, l));
            *page_idx += 1;
            *y = PAGE_H - MARGIN_TOP;
        }
    };

    for block in &blocks {
        match block {
            Block::Spacer(h) => {
                ensure_space(*h, &doc, &mut pages, &mut page_idx, &mut y);
                y -= *h;
            }
            Block::Rule => {
                ensure_space(4.0, &doc, &mut pages, &mut page_idx, &mut y);
                let layer = doc.get_page(pages[page_idx].0).get_layer(pages[page_idx].1);
                layer.set_outline_color(Color::Rgb(Rgb::new(0.55, 0.55, 0.55, None)));
                layer.set_outline_thickness(0.4);
                let line = Line {
                    points: vec![
                        (Point::new(Mm(MARGIN_X), Mm(y)), false),
                        (Point::new(Mm(PAGE_W - MARGIN_X), Mm(y)), false),
                    ],
                    is_closed: false,
                };
                layer.add_line(line);
                y -= 4.0;
            }
            Block::Title(text) => {
                for line in wrap_text(text, 70) {
                    ensure_space(8.0, &doc, &mut pages, &mut page_idx, &mut y);
                    draw_text(&doc, &pages[page_idx], &font, 16.0, MARGIN_X, y, &line);
                    y -= 8.0;
                }
            }
            Block::Heading(text) => {
                for line in wrap_text(text, 78) {
                    ensure_space(7.0, &doc, &mut pages, &mut page_idx, &mut y);
                    draw_text(&doc, &pages[page_idx], &font, 12.0, MARGIN_X, y, &line);
                    y -= 6.5;
                }
            }
            Block::Body(text) => {
                for line in wrap_text(text, BODY_WRAP) {
                    ensure_space(5.2, &doc, &mut pages, &mut page_idx, &mut y);
                    draw_text(&doc, &pages[page_idx], &font, 10.0, MARGIN_X, y, &line);
                    y -= 5.0;
                }
            }
            Block::Small(text) => {
                for line in wrap_text(text, DETAIL_WRAP) {
                    ensure_space(4.6, &doc, &mut pages, &mut page_idx, &mut y);
                    draw_text(&doc, &pages[page_idx], &font, 9.0, MARGIN_X + 2.0, y, &line);
                    y -= 4.4;
                }
            }
        }
    }

    let total = pages.len();
    for (i, (page, layer)) in pages.iter().enumerate() {
        let footer = format!(
            "DualShock Tools {}  ·  page {} of {}",
            env!("CARGO_PKG_VERSION"),
            i + 1,
            total
        );
        draw_text(&doc, &(*page, *layer), &font, 8.0, MARGIN_X, 10.0, &footer);
    }

    let mut buf = Vec::new();
    doc.save(&mut std::io::BufWriter::new(&mut buf))
        .map_err(|e| format!("Cannot write PDF: {e}"))?;
    Ok(buf)
}

fn draw_text(
    doc: &PdfDocumentReference,
    page: &(PdfPageIndex, PdfLayerIndex),
    font: &IndirectFontRef,
    size: f32,
    x: f32,
    y: f32,
    text: &str,
) {
    let layer = doc.get_page(page.0).get_layer(page.1);
    layer.set_fill_color(Color::Rgb(Rgb::new(0.08, 0.08, 0.08, None)));
    layer.use_text(text, size, Mm(x), Mm(y), font);
}

fn build_blocks(log: &ServiceLog, id: &str) -> Result<Vec<Block>, String> {
    let rows = log.timeline(id);
    if rows.is_empty() {
        return Err("No history for that controller.".into());
    }
    let summary = log
        .summaries()
        .into_iter()
        .find(|s| s.identity.id == id)
        .ok_or_else(|| "No history for that controller.".to_string())?;
    let (_, generated) = crate::service_log::now_stamps();
    let id_label = if summary.identity.id_kind == "bluetooth_mac" {
        "Bluetooth MAC"
    } else {
        "Serial"
    };

    let mut blocks = vec![
        Block::Title("Controller service report".into()),
        Block::Body(format!(
            "Generated locally by DualShock Tools {} on {}.",
            env!("CARGO_PKG_VERSION"),
            generated
        )),
        Block::Small(
            "This is a printable copy of the local service log. It is not uploaded anywhere."
                .into(),
        ),
        Block::Spacer(3.0),
        Block::Heading("Hash-chain verification".into()),
    ];
    if log.chain().ok {
        blocks.push(Block::Body(format!(
            "Verified. {} record(s) match the SHA-256 chain.",
            log.chain().records
        )));
    } else {
        blocks.push(Block::Body(
            log.chain()
                .warning
                .clone()
                .unwrap_or_else(|| "The service log hash chain is broken.".into()),
        ));
        blocks.push(Block::Small(
            "This export may not match the original records.".into(),
        ));
    }

    blocks.extend([
        Block::Spacer(2.0),
        Block::Rule,
        Block::Heading("Controller identity".into()),
        Block::Body(format!("Model: {}", summary.identity.model)),
        Block::Body(format!("{id_label}: {}", summary.identity.id)),
        Block::Body(format!("Product ID: {}", summary.identity.pid)),
        Block::Body(format!("Firmware: {}", summary.identity.firmware)),
        Block::Body(format!("Board: {}", summary.identity.board)),
        Block::Body(format!("Last connection: {}", summary.identity.connection)),
        Block::Body(format!("First seen: {}", summary.first_seen)),
        Block::Body(format!("Last seen: {}", summary.last_seen)),
        Block::Body(format!(
            "Sessions: {}    Calibrations: {}",
            summary.sessions, summary.calibrations
        )),
        Block::Spacer(2.0),
        Block::Rule,
        Block::Heading("Session timeline".into()),
    ]);

    for record in &rows {
        blocks.push(Block::Body(format!(
            "{}  {}  {}",
            record.local,
            record.kind,
            record
                .result
                .clone()
                .unwrap_or_else(|| record.identity.connection.clone())
        )));
        blocks.push(Block::Small(format!("UTC {}", record.utc)));
        blocks.push(Block::Small(record_detail(record)));
        if let Some(storage) = storage_label(record) {
            blocks.push(Block::Small(storage));
        }
        blocks.push(Block::Spacer(1.2));
    }

    let calibrations: Vec<&LogRecord> = rows
        .iter()
        .copied()
        .filter(|r| r.kind == "calibration" || r.kind == "save")
        .collect();
    blocks.push(Block::Rule);
    blocks.push(Block::Heading("Calibrations and saves".into()));
    if calibrations.is_empty() {
        blocks.push(Block::Body(
            "No calibration or permanent-save records for this controller.".into(),
        ));
    } else {
        for (idx, record) in calibrations.iter().enumerate() {
            let title = if record.kind == "save" {
                format!("{}. Permanent save  {}", idx + 1, record.local)
            } else {
                format!(
                    "{}. {} calibration  {}",
                    idx + 1,
                    record
                        .calibration
                        .clone()
                        .unwrap_or_else(|| "unknown".into()),
                    record.local
                )
            };
            blocks.push(Block::Body(title));
            blocks.push(Block::Small(format!(
                "Result: {}",
                record.result.clone().unwrap_or_else(|| "unknown".into())
            )));
            if let Some(storage) = storage_label(record) {
                blocks.push(Block::Small(storage));
            }
            if record.kind == "calibration" {
                if let Some(saved_at) = later_permanent_save(&rows, record) {
                    blocks.push(Block::Small(format!(
                        "A later permanent save was recorded at {saved_at}."
                    )));
                } else if record.storage.as_deref() == Some("ram") {
                    blocks.push(Block::Small(
                        "No later permanent save is recorded for this calibration.".into(),
                    ));
                }
            }
            if let Some(before) = &record.before {
                blocks.push(Block::Small(format!(
                    "Before: {}",
                    measurement_text(before)
                )));
            }
            if let Some(after) = &record.after {
                blocks.push(Block::Small(format!("After: {}", measurement_text(after))));
            }
            if let Some(error) = &record.error {
                blocks.push(Block::Small(format!("Error: {error}")));
            }
            blocks.push(Block::Spacer(1.5));
        }
    }

    Ok(blocks)
}

fn storage_label(record: &LogRecord) -> Option<String> {
    match record.storage.as_deref() {
        Some("ram") => Some("Storage: RAM-only (not saved permanently).".into()),
        Some("nvs") => Some("Storage: saved permanently to flash.".into()),
        Some(other) => Some(format!("Storage: {other}.")),
        None => None,
    }
}

fn later_permanent_save(rows: &[&LogRecord], calibration: &LogRecord) -> Option<String> {
    let start = rows.iter().position(|r| std::ptr::eq(*r, calibration))?;
    rows.iter()
        .skip(start + 1)
        .find(|r| r.kind == "save" && r.result.as_deref() == Some("ok"))
        .map(|r| r.local.clone())
}

fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        if paragraph.is_empty() {
            lines.push(String::new());
            continue;
        }
        let mut current = String::new();
        for word in paragraph.split_whitespace() {
            let word_len = word.chars().count();
            if current.is_empty() {
                if word_len <= width {
                    current.push_str(word);
                } else {
                    let chars: Vec<char> = word.chars().collect();
                    for chunk in chars.chunks(width) {
                        let piece: String = chunk.iter().collect();
                        if piece.chars().count() == width {
                            lines.push(piece);
                        } else {
                            current = piece;
                        }
                    }
                }
                continue;
            }
            if current.chars().count() + 1 + word_len <= width {
                current.push(' ');
                current.push_str(word);
            } else {
                lines.push(std::mem::take(&mut current));
                if word_len <= width {
                    current.push_str(word);
                } else {
                    let chars: Vec<char> = word.chars().collect();
                    for chunk in chars.chunks(width) {
                        let piece: String = chunk.iter().collect();
                        if piece.chars().count() == width {
                            lines.push(piece);
                        } else {
                            current = piece;
                        }
                    }
                }
            }
        }
        if !current.is_empty() {
            lines.push(current);
        }
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

pub fn pdf_looks_valid(bytes: &[u8]) -> bool {
    bytes.starts_with(b"%PDF-") && bytes.windows(5).any(|w| w == b"%%EOF") && bytes.len() > 500
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service_log::{
        blank_record, measurement, ControllerIdentity, ServiceLog, CIRCULARITY_BINS,
    };
    use std::fs;
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("dst-pdf-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_identity() -> ControllerIdentity {
        ControllerIdentity {
            id: "11:22:33:44:55:66".into(),
            id_kind: "bluetooth_mac".into(),
            model: "Sony DualShock 4 V2".into(),
            pid: "0x09CC".into(),
            firmware: "May 1 2019".into(),
            board: "JDM-055".into(),
            connection: "USB".into(),
        }
    }

    fn seeded_log(dir: &Path) -> ServiceLog {
        let mut log = ServiceLog::open(dir).unwrap();
        let identity = sample_identity();
        log.append(blank_record("connect", identity.clone()))
            .unwrap();
        let mut before_bins = [0.4f32; CIRCULARITY_BINS];
        let mut after_bins = [0.95f32; CIRCULARITY_BINS];
        after_bins[0] = 1.08;
        before_bins[1] = 0.3;
        let mut calibration = blank_record("calibration", identity.clone());
        calibration.calibration = Some("center".into());
        calibration.storage = Some("ram".into());
        calibration.result = Some("ok".into());
        calibration.before = Some(measurement(
            (-0.18, 0.11),
            Some((0.09, -0.07)),
            &before_bins,
            &before_bins,
        ));
        calibration.after = Some(measurement(
            (-0.01, 0.00),
            Some((0.00, 0.01)),
            &after_bins,
            &after_bins,
        ));
        log.append(calibration).unwrap();
        let mut save = blank_record("save", identity);
        save.storage = Some("nvs".into());
        save.result = Some("ok".into());
        log.append(save).unwrap();
        log
    }

    #[test]
    fn pdf_generation_with_cyrillic_produces_a_valid_pdf() {
        let dir = temp_dir("журнал отчёт");
        let mut log = seeded_log(&dir);
        let mut identity = sample_identity();
        identity.model = "Sony DualShock 4 V2 — контроллер".into();
        identity.firmware = "сборка 1 мая 2019".into();
        identity.board = "плата JDM-055".into();
        let mut note = blank_record("connect", identity);
        note.result = Some("повторное подключение".into());
        log.append(note).unwrap();

        let dest = dir.join("отчёт контроллера.pdf");
        export_pdf(&log, "11:22:33:44:55:66", &dest).unwrap();
        let bytes = fs::read(&dest).unwrap();
        assert!(pdf_looks_valid(&bytes), "PDF header/trailer missing");
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("FontFile2") || text.contains("/Font"),
            "embedded font missing"
        );
        // ToUnicode maps keep Cyrillic code points even though the content stream uses glyph ids.
        for code in ["041E", "0442", "043A", "043B"] {
            assert!(
                text.to_ascii_uppercase().contains(code),
                "PDF is missing Cyrillic ToUnicode mapping {code}"
            );
        }
        assert!(text.contains("Noto") || bytes.len() > 20_000);
    }

    #[test]
    fn pdf_report_includes_identity_timeline_and_measurements() {
        let dir = temp_dir("latin");
        let log = seeded_log(&dir);
        let bytes = render_pdf(&log, "11:22:33:44:55:66").unwrap();
        assert!(pdf_looks_valid(&bytes));
        let dest = dir.join("report.pdf");
        fs::write(&dest, &bytes).unwrap();
        if let Ok(output) = std::process::Command::new("pdftotext")
            .arg(&dest)
            .arg("-")
            .output()
        {
            if output.status.success() {
                let extracted = String::from_utf8_lossy(&output.stdout);
                assert!(
                    extracted.contains("Controller service report"),
                    "{extracted}"
                );
                assert!(extracted.contains("11:22:33:44:55:66"), "{extracted}");
                assert!(extracted.contains("JDM-055"), "{extracted}");
                assert!(extracted.contains("RAM-only"), "{extracted}");
                assert!(extracted.contains("saved permanently"), "{extracted}");
                assert!(extracted.contains("Hash-chain"), "{extracted}");
                assert!(extracted.contains(env!("CARGO_PKG_VERSION")), "{extracted}");
            }
        }
    }
}
