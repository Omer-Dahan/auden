//! Draws a printed page as an A4 PDF with an embedded Hebrew font. PDF has no text layout of its
//! own, so lines are wrapped here and each is split into runs in visual order.

use auden_core::print::{PrintPage, day};
use krilla::Document;
use krilla::geom::{PathBuilder, Point, Rect};
use krilla::page::PageSettings;
use krilla::surface::Surface;
use krilla::text::{Font, TextDirection};
use unicode_bidi::{BidiInfo, Level};

use crate::StoreError;

const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Assistant-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../assets/fonts/Assistant-Bold.ttf");

const WIDTH: f32 = 595.0;
const HEIGHT: f32 = 842.0;
const MARGIN: f32 = 48.0;
const LEFT: f32 = MARGIN;
const RIGHT: f32 = WIDTH - MARGIN;
const BOTTOM: f32 = HEIGHT - MARGIN;
const TEXT: f32 = 10.5;
const GAP: f32 = 4.0;
/// Between the frame of a box and the text in it.
const PAD: f32 = 8.0;
/// The thickness of rules and frames.
const LINE: f32 = 0.6;

struct Face {
    font: Font,
    shaper: rustybuzz::Face<'static>,
}

impl Face {
    fn load(data: &'static [u8]) -> Result<Self, StoreError> {
        let broken = || StoreError::Pdf("הגופן המוטמע פגום".to_owned());
        Ok(Self {
            font: Font::new(data.to_vec().into(), 0).ok_or_else(broken)?,
            shaper: rustybuzz::Face::from_slice(data, 0).ok_or_else(broken)?,
        })
    }

    fn width(&self, text: &str, size: f32, direction: rustybuzz::Direction) -> f32 {
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        buffer.set_direction(direction);
        let glyphs = rustybuzz::shape(&self.shaper, &[], buffer);
        let units: i32 = glyphs.glyph_positions().iter().map(|g| g.x_advance).sum();
        units as f32 * size / self.shaper.units_per_em() as f32
    }
}

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    bold: bool,
}

const PLAIN: Style = Style {
    size: TEXT,
    bold: false,
};
const STRONG: Style = Style {
    size: TEXT,
    bold: true,
};

struct Run {
    text: String,
    rtl: bool,
    width: f32,
}

/// Something to draw, placed from the top left corner.
enum Shape {
    Text {
        x: f32,
        y: f32,
        style: Style,
        run: Run,
    },
    Rule {
        x: f32,
        y: f32,
        width: f32,
    },
    Frame {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    },
}

/// Which edge of a text is at the given position.
#[derive(Clone, Copy)]
enum Edge {
    Right,
    Left,
}

struct Layout {
    regular: Face,
    bold: Face,
    pages: Vec<Vec<Shape>>,
    /// The top of the next line on the last page.
    y: f32,
    /// Every line of text drawn so far, in reading order.
    lines: Vec<String>,
}

impl Layout {
    fn face(&self, style: Style) -> &Face {
        if style.bold {
            &self.bold
        } else {
            &self.regular
        }
    }

    /// The runs of a line, from left to right. The paragraph direction is right to left.
    fn runs(&self, text: &str, style: Style) -> Vec<Run> {
        let bidi = BidiInfo::new(text, Some(Level::rtl()));
        let Some(paragraph) = bidi.paragraphs.first() else {
            return Vec::new();
        };
        let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
        runs.into_iter()
            .map(|range| {
                let rtl = levels[range.start].is_rtl();
                let direction = if rtl {
                    rustybuzz::Direction::RightToLeft
                } else {
                    rustybuzz::Direction::LeftToRight
                };
                let text = text[range].to_owned();
                let width = self.face(style).width(&text, style.size, direction);
                Run { text, rtl, width }
            })
            .collect()
    }

    fn width(&self, text: &str, style: Style) -> f32 {
        self.runs(text, style).iter().map(|run| run.width).sum()
    }

    /// Breaks a text into lines that fit, inside a word only when the word alone is too wide.
    fn wrap(&self, text: &str, style: Style, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let joined = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if self.width(&joined, style) <= width {
                    line = joined;
                    continue;
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                }
                for letter in word.chars() {
                    line.push(letter);
                    if line.chars().count() > 1 && self.width(&line, style) > width {
                        line.pop();
                        lines.push(std::mem::replace(&mut line, letter.to_string()));
                    }
                }
            }
            lines.push(line);
        }
        lines
    }

    fn push(&mut self, shape: Shape) {
        if let Some(page) = self.pages.last_mut() {
            page.push(shape);
        }
    }

    /// One line of text with its top at the current position, which does not move.
    fn text(&mut self, text: &str, style: Style, at: f32, edge: Edge) {
        self.lines.push(text.to_owned());
        let runs = self.runs(text, style);
        let mut x = match edge {
            Edge::Left => at,
            Edge::Right => at - runs.iter().map(|run| run.width).sum::<f32>(),
        };
        let y = self.y + style.size;
        for run in runs {
            let width = run.width;
            self.push(Shape::Text { x, y, style, run });
            x += width;
        }
    }

    fn down(&mut self, style: Style) {
        self.y += style.size * 1.35;
    }

    fn rule(&mut self, x: f32, width: f32) {
        self.push(Shape::Rule {
            x,
            y: self.y + GAP / 2.0,
            width,
        });
        self.y += GAP * 2.0;
    }

    /// Wrapped lines against the right margin.
    fn paragraph(&mut self, text: &str, style: Style, width: f32) {
        for line in self.wrap(text, style, width) {
            self.room(style.size * 1.35);
            self.text(&line, style, RIGHT, Edge::Right);
            self.down(style);
        }
    }

    /// Wrapped lines against the right margin, in a frame as wide as the longest of them.
    fn boxed(&mut self, lines: &[(&str, Style)]) {
        let lines: Vec<(String, Style)> = lines
            .iter()
            .flat_map(|&(text, style)| {
                self.wrap(text, style, RIGHT - LEFT - PAD * 2.0)
                    .into_iter()
                    .map(move |line| (line, style))
            })
            .collect();
        let widest = lines
            .iter()
            .map(|(line, style)| self.width(line, *style))
            .fold(0.0, f32::max);
        let height: f32 = lines.iter().map(|(_, style)| style.size * 1.35).sum();
        self.room(height + PAD * 2.0 + GAP);
        let width = widest + PAD * 2.0;
        self.push(Shape::Frame {
            x: RIGHT - width,
            y: self.y + GAP,
            width,
            height: height + PAD * 2.0,
        });
        self.y += GAP + PAD;
        for (line, style) in lines {
            self.text(&line, style, RIGHT - PAD, Edge::Right);
            self.down(style);
        }
        self.y += PAD + GAP;
    }

    /// Starts a new page when this one has less than `height` left.
    fn room(&mut self, height: f32) -> bool {
        if self.y + height <= BOTTOM {
            return false;
        }
        self.pages.push(Vec::new());
        self.y = MARGIN;
        true
    }

    /// The right edge and width of every column, the first one at the right.
    fn columns(page: &PrintPage) -> Vec<(f32, f32)> {
        let mut right = RIGHT;
        page.columns
            .iter()
            .map(|column| {
                let width = (RIGHT - LEFT) * f32::from(column.width) / 100.0;
                let placed = (right, width);
                right -= width;
                placed
            })
            .collect()
    }

    fn table_row(&mut self, page: &PrintPage, cells: &[&str], style: Style) {
        let columns = Self::columns(page);
        let cells: Vec<Vec<String>> = cells
            .iter()
            .zip(&columns)
            .map(|(cell, &(_, width))| self.wrap(cell, style, width - GAP * 2.0))
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        let top = self.y;
        for ((lines, &(right, width)), column) in cells.iter().zip(&columns).zip(page.columns) {
            self.y = top;
            for line in lines {
                if column.numeric {
                    self.text(line, style, right - width + GAP, Edge::Left);
                } else {
                    self.text(line, style, right - GAP, Edge::Right);
                }
                self.down(style);
            }
        }
        self.y = top + style.size * 1.35 * height as f32;
        self.rule(LEFT, RIGHT - LEFT);
    }

    fn lay_out(&mut self, page: &PrintPage) {
        let title = Style {
            size: 18.0,
            bold: true,
        };
        let heading = Style {
            size: 14.0,
            bold: true,
        };
        self.text(page.mark.label(), heading, LEFT, Edge::Left);
        self.paragraph(&page.seller.name, title, RIGHT - LEFT - 80.0);
        for line in page.seller_lines() {
            self.paragraph(&line, PLAIN, RIGHT - LEFT);
        }
        self.rule(LEFT, RIGHT - LEFT);
        self.y += 12.0;
        self.paragraph(&page.title, heading, RIGHT - LEFT);
        self.paragraph(&format!("תאריך: {}", day(page.date)), PLAIN, RIGHT - LEFT);
        if page.cancelled {
            self.paragraph("מסמך מבוטל", heading, RIGHT - LEFT);
        }
        if let Some(line) = &page.allocation {
            let muted = Style {
                size: 9.0,
                bold: false,
            };
            let mut lines = vec![(line.as_str(), heading)];
            lines.extend(page.allocation_source().map(|source| (source, muted)));
            self.boxed(&lines);
        }
        let headlines = page.donation_headlines();
        if page.donation.is_some() && !headlines.is_empty() {
            let lines: Vec<_> = headlines.iter().map(|l| (l.as_str(), heading)).collect();
            self.boxed(&lines);
        } else {
            for line in headlines {
                self.paragraph(&line, heading, RIGHT - LEFT);
            }
        }
        for line in page.donation_lines() {
            self.paragraph(&line, PLAIN, RIGHT - LEFT);
        }
        self.y += 10.0;
        let recipient = page.recipient_lines();
        if page.donation.is_some() {
            let lines: Vec<_> = recipient.iter().map(|l| (l.as_str(), PLAIN)).collect();
            self.boxed(&lines);
        } else {
            for line in recipient {
                self.paragraph(&line, PLAIN, RIGHT - LEFT);
            }
        }
        self.y += 16.0;

        let headers: Vec<&str> = page.columns.iter().map(|column| column.title).collect();
        self.table_row(page, &headers, STRONG);
        for row in &page.rows {
            let cells: Vec<&str> = row.iter().map(String::as_str).collect();
            let lines = cells
                .iter()
                .zip(Self::columns(page))
                .map(|(cell, (_, width))| self.wrap(cell, PLAIN, width - GAP * 2.0).len())
                .max()
                .unwrap_or(1);
            if self.room(PLAIN.size * 1.35 * lines as f32 + GAP * 2.0) {
                self.table_row(page, &headers, STRONG);
            }
            self.table_row(page, &cells, PLAIN);
        }

        // The totals and the signature stay together.
        self.room(page.totals.len() as f32 * 22.0 + 90.0);
        self.y += 10.0;
        let width = 220.0;
        for (index, (label, amount)) in page.totals.iter().enumerate() {
            let last = index + 1 == page.totals.len();
            let style = if last { STRONG } else { PLAIN };
            if last {
                self.rule(LEFT, width);
            }
            self.text(label, style, LEFT + width, Edge::Right);
            self.text(amount, style, LEFT + GAP, Edge::Left);
            self.down(style);
        }
        if !page.notes.is_empty() {
            self.y += 16.0;
            self.paragraph(&format!("הערות: {}", page.notes), PLAIN, RIGHT - LEFT);
        }
        self.room(70.0);
        self.y += 52.0;
        self.rule(LEFT, 170.0);
        self.text("חתימה", PLAIN, LEFT + 170.0, Edge::Right);
    }

    fn number_pages(&mut self) {
        let count = self.pages.len();
        if count < 2 {
            return;
        }
        let pages = std::mem::take(&mut self.pages);
        for (index, shapes) in pages.into_iter().enumerate() {
            self.pages.push(shapes);
            self.y = BOTTOM + GAP * 2.0;
            let label = format!("עמוד {} מתוך {count}", index + 1);
            self.text(&label, PLAIN, RIGHT, Edge::Right);
        }
    }
}

fn laid_out(page: &PrintPage) -> Result<Layout, StoreError> {
    let mut layout = Layout {
        regular: Face::load(REGULAR)?,
        bold: Face::load(BOLD)?,
        pages: vec![Vec::new()],
        y: MARGIN,
        lines: Vec::new(),
    };
    layout.lay_out(page);
    layout.number_pages();
    Ok(layout)
}

/// The lines the PDF of a page draws, in reading order. The PDF itself holds glyphs in visual
/// order, so this is what its text is checked by.
pub fn pdf_lines(page: &PrintPage) -> Result<Vec<String>, StoreError> {
    Ok(laid_out(page)?.lines)
}

/// Fills rectangles, each given by its left, top, width and height.
fn fill(surface: &mut Surface, rects: &[(f32, f32, f32, f32)]) {
    for &(x, y, width, height) in rects {
        let mut path = PathBuilder::new();
        if let Some(rect) = Rect::from_xywh(x, y, width, height) {
            path.push_rect(rect);
        }
        if let Some(path) = path.finish() {
            surface.draw_path(&path);
        }
    }
}

pub(crate) fn render(page: &PrintPage) -> Result<Vec<u8>, StoreError> {
    let layout = laid_out(page)?;

    let settings = PageSettings::from_wh(WIDTH, HEIGHT)
        .ok_or_else(|| StoreError::Pdf("גודל עמוד לא תקין".to_owned()))?;
    let mut document = Document::new();
    for shapes in &layout.pages {
        let mut sheet = document.start_page_with(settings.clone());
        let mut surface = sheet.surface();
        for shape in shapes {
            match shape {
                Shape::Text { x, y, style, run } => {
                    let direction = if run.rtl {
                        TextDirection::RightToLeft
                    } else {
                        TextDirection::LeftToRight
                    };
                    surface.draw_text(
                        Point::from_xy(*x, *y),
                        layout.face(*style).font.clone(),
                        style.size,
                        &run.text,
                        false,
                        direction,
                    );
                }
                Shape::Rule { x, y, width } => fill(&mut surface, &[(*x, *y, *width, LINE)]),
                Shape::Frame {
                    x,
                    y,
                    width,
                    height,
                } => fill(
                    &mut surface,
                    &[
                        (*x, *y, *width, LINE),
                        (*x, *y + *height, *width + LINE, LINE),
                        (*x, *y, LINE, *height),
                        (*x + *width, *y, LINE, *height),
                    ],
                ),
            }
        }
        surface.finish();
        sheet.finish();
    }
    document
        .finish()
        .map_err(|error| StoreError::Pdf(format!("{error:?}")))
}
