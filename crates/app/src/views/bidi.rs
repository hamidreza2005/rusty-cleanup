//! Persian, Arabic and Hebrew text. egui joins the letters but has no
//! right-to-left support, so anything that shows a file name goes through
//! [`on_screen`], which puts the text in the order it appears on screen.

use eframe::egui::text::{ByteIndex, LayoutJob, LayoutSection, TextFormat};
use eframe::egui::{Align, FontSelection, RichText, Ui, WidgetText};
use std::fmt::Display;
use unicode_bidi::{BidiClass, BidiInfo, Level, bidi_class};

pub fn on_screen(ui: &Ui, text: impl Into<RichText>) -> WidgetText {
    let text = text.into();
    if !needs_ordering(text.text()) {
        return text.into();
    }
    let styled = WidgetText::from(text).into_layout_job(ui.style(), FontSelection::Default, Align::Center);
    let format: TextFormat = styled.sections.first().map(|s| s.format.clone()).unwrap_or_default();
    in_sections(&styled.text, format).into()
}

/// One section for each piece, so each is shaped on its own.
fn in_sections(text: &str, format: TextFormat) -> LayoutJob {
    let mut job = LayoutJob::default();
    for piece in pieces(text) {
        let start = job.text.len();
        job.text += &piece;
        // Not `append`, which joins sections that look the same.
        let byte_range = ByteIndex(start)..ByteIndex(job.text.len());
        job.sections.push(LayoutSection { byte_range, ..LayoutSection::new(ByteIndex(0)..ByteIndex(0), format.clone()) });
    }
    job
}

/// For a name put into a longer text: without this, a right-to-left name takes
/// the numbers after it into its own order.
pub fn apart(name: impl Display) -> String {
    let name = name.to_string();
    if needs_ordering(&name) { format!("\u{2068}{name}\u{2069}") } else { name }
}

fn needs_ordering(text: &str) -> bool {
    text.chars().any(|c| is_letter(c) || bidi_class(c) == BidiClass::AN || is_other_digit(c))
}

/// A letter that is written right to left.
fn is_letter(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::R | BidiClass::AL) && !c.is_numeric()
}

/// Persian and Arabic digits. egui would draw a row of them backwards, so each
/// has to be a piece of its own.
fn is_other_digit(c: char) -> bool {
    c >= '\u{590}' && c.is_numeric()
}

/// `text` cut up and arranged from left to right. A word of right-to-left
/// letters stays whole, because its letters join.
fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Each name set [`apart`], and each part of a path, is arranged on its own,
    // or two folders next to each other would swap places.
    for part in text.split(['\u{2068}', '\u{2069}']).flat_map(|t| t.split_inclusive(['/', '\\'])) {
        let name = part.trim_end_matches(['/', '\\']);
        arrange(name, &mut out);
        out.extend((name.len() < part.len()).then(|| part[name.len()..].to_string()));
    }
    out
}

/// [`pieces`] of text that has no path separator in it.
fn arrange(text: &str, out: &mut Vec<String>) {
    let info = BidiInfo::new(text, Some(Level::ltr()));
    for paragraph in &info.paragraphs {
        let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
        for run in runs {
            let backwards = levels[run.start].is_rtl();
            let mut parts: Vec<String> = Vec::new();
            // Whether the last part can take another character.
            let mut open = false;
            for c in text[run].chars() {
                // Marks and joiners belong to the letter before them.
                let attached = matches!(bidi_class(c), BidiClass::NSM) || matches!(c, '\u{200C}' | '\u{200D}');
                let alone = if backwards { !is_letter(c) && !attached } else { is_other_digit(c) };
                let joins = open && !alone && (!backwards || parts.last().is_some_and(|p| p.starts_with(is_letter)));
                match parts.last_mut() {
                    Some(last) if joins => last.push(c),
                    _ => parts.push(if backwards { mirrored(c) } else { c }.to_string()),
                }
                open = !alone;
            }
            if backwards {
                parts.reverse();
            }
            out.append(&mut parts);
        }
    }
}

/// Brackets face the other way in right-to-left text.
fn mirrored(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pieces in screen order, with `|` between them.
    fn cut(text: &str) -> String {
        pieces(text).join("|")
    }

    #[test]
    fn english_is_left_alone() {
        for text in ["report (2).pdf", r"C:\Users\me", "café 12"] {
            assert!(!needs_ordering(text), "{text}");
        }
    }

    #[test]
    fn every_piece_is_its_own_section() {
        let job = in_sections("۱۴۰۴ سال", TextFormat::default());
        assert_eq!(job.sections.len(), pieces("۱۴۰۴ سال").len());
        assert_eq!(job.sections.last().map(|s| s.byte_range.end.0), Some(job.text.len()));
    }

    #[test]
    fn words_go_right_to_left() {
        assert_eq!(cut("سلام دنیا"), "دنیا| |سلام");
        assert_eq!(cut("می\u{200C}روم به"), "به| |می\u{200C}روم");
        assert_eq!(cut("שלום עולם"), "עולם| |שלום");
    }

    #[test]
    fn digits_keep_their_order() {
        assert_eq!(cut("۱۴۰۴"), "۱|۴|۰|۴");
        assert_eq!(cut("سال ۱۴۰۴"), "۱|۴|۰|۴| |سال");
        assert_eq!(cut("سال 2024"), "2024| |سال");
    }

    #[test]
    fn a_name_set_apart_leaves_the_numbers_after_it_alone() {
        assert_eq!(cut(&format!("{}  38 MB", apart("سفر"))), "سفر|  38 MB");
        assert_eq!(apart("report"), "report");
    }

    #[test]
    fn mixed_names_and_paths_stay_left_to_right() {
        assert_eq!(cut("گزارش.pdf"), "گزارش|.pdf");
        // The folders keep their order.
        assert_eq!(cut("/عکس/سفر شمال/a.jpg"), "/|عکس|/|شمال| |سفر|/|a.jpg");
        assert_eq!(cut("فیلم (نهایی) من"), "من| |(|نهایی|)| |فیلم");
    }
}
