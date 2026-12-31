//! Draws a printed page as an A4 PDF with an embedded Hebrew font. PDF has no text layout of its
//! own, so lines are wrapped here and each is split into runs in visual order.

use auden_core::print::{Column, PrintPage, ReportSheet, day};
use krilla::Document;
use krilla::color::luma;
use krilla::geom::{PathBuilder, Point, Rect};
use krilla::page::PageSettings;
use krilla::paint::Fill;
use krilla::surface::Surface;
use krilla::text::{Font, TextDirection};
use unicode_bidi::{BidiInfo, Level};

use crate::StoreError;

const REGULAR: &[u8] = include_bytes!("../../../assets/fonts/Assistant-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../../../assets/fonts/Assistant-Bold.ttf");

const WIDTH: f32 = 595.0;
const HEIGHT: f32 = 842.0;
// The page margins of the HTML sheet, 16mm at the top and sides and 20mm at the bottom.
const MARGIN: f32 = 45.35;
const LEFT: f32 = MARGIN;
const RIGHT: f32 = WIDTH - MARGIN;
const BOTTOM: f32 = HEIGHT - 56.7;
const TEXT: f32 = 10.5;
const GAP: f32 = 4.0;
/// Between the edge of a table cell and the text in it.
const CELL: f32 = 6.0;
/// The thickness of table rules.
const LINE: f32 = 0.75;
/// The thickness of the rule under the header and above the final total.
const HEAVY: f32 = 1.5;
/// Between two columns of the header.
const COLUMN_GAP: f32 = 24.0;
const SIGNATURE: f32 = 170.0;
/// The space above the signature line and what stands under it.
const SIGNATURE_HEIGHT: f32 = 48.0 + GAP + TEXT * LEADING;
const LEADING: f32 = 1.35;

// Grays of the HTML sheet, from black to white.
const INK: u8 = 0x14;
const MUTED: u8 = 0x4a;
const HEADER_RULE: u8 = 0x8a;
const BOX_RULE: u8 = 0xd6;
const ROW_RULE: u8 = 0xe2;
const PANEL: u8 = 0xf4;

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
    shade: u8,
}

impl Style {
    const fn new(size: f32, bold: bool) -> Self {
        Self {
            size,
            bold,
            shade: INK,
        }
    }

    const fn muted(self) -> Self {
        Self {
            shade: MUTED,
            ..self
        }
    }

    fn height(self) -> f32 {
        self.size * LEADING
    }
}

const PLAIN: Style = Style::new(TEXT, false);
const STRONG: Style = Style::new(TEXT, true);
const COLUMN_TITLE: Style = Style::new(9.5, true).muted();
const SMALL: Style = Style::new(9.0, false).muted();
const REPORT_PLAIN: Style = Style::new(9.0, false);
const REPORT_STRONG: Style = Style::new(9.0, true);
const REPORT_TITLE: Style = Style::new(9.0, true).muted();
const HEADING: Style = Style::new(13.0, true);
const TITLE: Style = Style::new(16.0, true);
const SELLER: Style = Style::new(18.0, true);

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
    Block {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        shade: u8,
    },
}

/// How a box around wrapped lines looks.
#[derive(Clone, Copy)]
struct Boxed {
    /// A box that is not as wide as the page takes the width of its longest line.
    full: bool,
    panel: bool,
    /// The thickness and shade of the frame.
    frame: Option<(f32, u8)>,
}

/// The allocation number and the section 46 approval.
const STAMP: Boxed = Boxed {
    full: false,
    panel: false,
    frame: Some((1.1, INK)),
};
const DONOR: Boxed = Boxed {
    full: true,
    panel: false,
    frame: Some((1.1, INK)),
};
const PARTY: Boxed = Boxed {
    full: true,
    panel: true,
    frame: None,
};
const NOTES: Boxed = Boxed {
    full: true,
    panel: false,
    frame: Some((LINE, BOX_RULE)),
};
const BOX_PAD_X: f32 = 12.0;
const BOX_PAD_Y: f32 = 7.0;

/// The columns of a table and the padding of its cells.
#[derive(Clone, Copy)]
struct Grid {
    columns: &'static [Column],
    pad: f32,
}

/// The padding of a report cell.
const REPORT_PAD: f32 = 3.0;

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
        self.y += style.height();
    }

    fn block(&mut self, x: f32, y: f32, width: f32, height: f32, shade: u8) {
        self.push(Shape::Block {
            x,
            y,
            width,
            height,
            shade,
        });
    }

    /// A line across at the current position, which moves below it.
    fn rule(&mut self, x: f32, width: f32, thickness: f32, shade: u8) {
        self.block(x, self.y, width, thickness, shade);
        self.y += thickness;
    }

    /// Wrapped lines against the right margin.
    fn paragraph(&mut self, text: &str, style: Style, width: f32) {
        for line in self.wrap(text, style, width) {
            self.room(style.height());
            self.text(&line, style, RIGHT, Edge::Right);
            self.down(style);
        }
    }

    fn box_lines(&self, lines: &[(&str, Style)]) -> Vec<(String, Style)> {
        lines
            .iter()
            .flat_map(|&(text, style)| {
                self.wrap(text, style, RIGHT - LEFT - BOX_PAD_X * 2.0)
                    .into_iter()
                    .map(move |line| (line, style))
            })
            .collect()
    }

    /// Wrapped lines in a box against the right margin. A box too tall for a page is left out
    /// and its lines flow over the pages.
    fn boxed(&mut self, lines: &[(&str, Style)], look: Boxed) {
        let lines = self.box_lines(lines);
        let height: f32 = lines.iter().map(|(_, style)| style.height()).sum();
        let height = height + BOX_PAD_Y * 2.0;
        if height > BOTTOM - MARGIN {
            for (line, style) in lines {
                self.paragraph(&line, style, RIGHT - LEFT);
            }
            return;
        }
        self.room(height);
        let width = if look.full {
            RIGHT - LEFT
        } else {
            let widest = lines
                .iter()
                .map(|(line, style)| self.width(line, *style))
                .fold(0.0, f32::max);
            widest + BOX_PAD_X * 2.0
        };
        let (x, y) = (RIGHT - width, self.y);
        if look.panel {
            self.block(x, y, width, height, PANEL);
        }
        if let Some((line, shade)) = look.frame {
            self.block(x, y, width, line, shade);
            self.block(x, y + height - line, width, line, shade);
            self.block(x, y, line, height, shade);
            self.block(x + width - line, y, line, height, shade);
        }
        self.y += BOX_PAD_Y;
        for (line, style) in lines {
            self.text(&line, style, RIGHT - BOX_PAD_X, Edge::Right);
            self.down(style);
        }
        self.y += BOX_PAD_Y;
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
    fn columns(columns: &[Column]) -> Vec<(f32, f32)> {
        let mut right = RIGHT;
        columns
            .iter()
            .map(|column| {
                let width = (RIGHT - LEFT) * f32::from(column.width) / 100.0;
                let placed = (right, width);
                right -= width;
                placed
            })
            .collect()
    }

    /// The wrapped text of every cell of a table row.
    fn cells(&self, grid: Grid, cells: &[&str], style: Style) -> Vec<Vec<String>> {
        cells
            .iter()
            .zip(Self::columns(grid.columns))
            .map(|(cell, (_, width))| self.wrap(cell, style, width - grid.pad * 2.0))
            .collect()
    }

    fn row_height(&self, grid: Grid, cells: &[&str], style: Style) -> f32 {
        let lines = self.cells(grid, cells, style);
        let lines = lines.iter().map(Vec::len).max().unwrap_or(1);
        style.height() * lines as f32 + grid.pad * 2.0 + LINE
    }

    fn table_row(&mut self, grid: Grid, cells: &[&str], style: Style, rule: u8) {
        let columns = Self::columns(grid.columns);
        let height = self.row_height(grid, cells, style);
        let cells = self.cells(grid, cells, style);
        let top = self.y;
        for ((lines, &(right, width)), column) in cells.iter().zip(&columns).zip(grid.columns) {
            self.y = top + grid.pad;
            for line in lines {
                if column.numeric {
                    self.text(line, style, right - width + grid.pad, Edge::Left);
                } else {
                    self.text(line, style, right - grid.pad, Edge::Right);
                }
                self.down(style);
            }
        }
        self.y = top + height - LINE;
        self.rule(LEFT, RIGHT - LEFT, LINE, rule);
    }

    /// The mark, number and date at the left, opposite the business at the right.
    fn header(&mut self, page: &PrintPage, number: Option<&str>) {
        let mark = Style::new(16.0, true);
        let mut meta = vec![(page.mark.label().to_owned(), mark)];
        meta.extend(number.map(|number| (format!("מספר {number}"), HEADING)));
        meta.push((format!("תאריך: {}", day(page.date)), PLAIN));
        self.masthead(&meta, &page.seller.name, &page.seller_lines());
    }

    /// The lines at the left beside the business at the right, and the rule under both.
    fn masthead(&mut self, meta: &[(String, Style)], name: &str, seller: &[String]) {
        let meta_width = meta
            .iter()
            .map(|(line, style)| self.width(line, *style))
            .fold(0.0, f32::max);

        let top = self.y;
        for &(ref line, style) in meta {
            self.text(line, style, LEFT, Edge::Left);
            self.down(style);
        }
        let meta_bottom = self.y;

        self.y = top;
        let width = RIGHT - LEFT - meta_width - COLUMN_GAP;
        self.paragraph(name, SELLER, width);
        for line in seller {
            self.paragraph(line, PLAIN, width);
        }
        self.y = self.y.max(meta_bottom) + 12.0;
        self.rule(LEFT, RIGHT - LEFT, HEAVY, INK);
    }

    /// The padding, style and height of a line of the totals. The last one is set apart.
    fn total_look(count: usize, index: usize) -> (f32, Style, f32) {
        let (pad, style) = if index + 1 == count {
            (CELL, HEADING)
        } else {
            (3.0, PLAIN)
        };
        (pad, style, style.height() + pad * 2.0)
    }

    fn totals_height(page: &PrintPage) -> f32 {
        let lines: f32 = (0..page.totals.len())
            .map(|index| Self::total_look(page.totals.len(), index).2)
            .sum();
        12.0 + lines + HEAVY
    }

    /// Each label shares its line with its amount, so no break can come between them.
    fn totals(&mut self, totals: &[(String, String)]) {
        let mut label_width: f32 = 0.0;
        let mut amount_width: f32 = 0.0;
        for (index, (label, amount)) in totals.iter().enumerate() {
            let style = Self::total_look(totals.len(), index).1;
            label_width = label_width.max(self.width(label, style));
            amount_width = amount_width.max(self.width(amount, style));
        }
        let width = ((RIGHT - LEFT) * 0.45).max(label_width + amount_width + CELL * 6.0);

        self.y += 12.0;
        for (index, (label, amount)) in totals.iter().enumerate() {
            let (pad, style, height) = Self::total_look(totals.len(), index);
            if index + 1 == totals.len() {
                self.rule(LEFT, width, HEAVY, INK);
                self.block(LEFT, self.y, width, height, PANEL);
            }
            let top = self.y;
            self.y += pad;
            self.text(label, style, LEFT + width - CELL, Edge::Right);
            self.text(amount, style, LEFT + CELL, Edge::Left);
            self.y = top + height;
        }
    }

    /// The table and its totals. The last row goes with the totals to the same page, under a
    /// repeated header when that page is a new one.
    fn table(&mut self, page: &PrintPage, notes: &str) {
        let headers: Vec<&str> = page.columns.iter().map(|column| column.title).collect();
        let grid = Grid {
            columns: page.columns,
            pad: CELL,
        };
        let header_height = self.row_height(grid, &headers, COLUMN_TITLE);
        let totals = Self::totals_height(page);
        // The notes and signature come along when a page can hold them too.
        let mut after = SIGNATURE_HEIGHT;
        if !notes.is_empty() {
            let lines = self.box_lines(&[(notes, PLAIN)]).len();
            after += 18.0 + PLAIN.height() * lines as f32 + BOX_PAD_Y * 2.0;
        }

        if page.rows.is_empty() {
            self.table_row(grid, &headers, COLUMN_TITLE, HEADER_RULE);
            self.room(totals);
        }
        for (index, row) in page.rows.iter().enumerate() {
            let cells: Vec<&str> = row.iter().map(String::as_str).collect();
            let mut need = self.row_height(grid, &cells, PLAIN);
            if index == 0 {
                need += header_height;
            }
            if index + 1 == page.rows.len() {
                need += totals;
                if header_height + need + after <= BOTTOM - MARGIN {
                    need += after;
                }
            }
            if self.room(need) || index == 0 {
                self.table_row(grid, &headers, COLUMN_TITLE, HEADER_RULE);
            }
            self.table_row(grid, &cells, PLAIN, ROW_RULE);
        }
        self.totals(&page.totals);
    }

    fn lay_out(&mut self, page: &PrintPage) {
        // The number stands with the mark and the date, so the title line holds the kind alone.
        let (kind, number) = match page.title.rsplit_once(" מספר ") {
            Some((kind, number)) => (kind, Some(number)),
            None => (page.title.as_str(), None),
        };
        self.header(page, number);
        self.y += 18.0;
        self.paragraph(kind, TITLE, RIGHT - LEFT);
        self.y += 6.0;
        if page.cancelled {
            self.paragraph("מסמך מבוטל", TITLE, RIGHT - LEFT);
            self.y += 9.0;
        }
        if let Some(line) = &page.allocation {
            let mut lines = vec![(line.as_str(), HEADING)];
            lines.extend(page.allocation_source().map(|source| (source, SMALL)));
            self.boxed(&lines, STAMP);
            self.y += 12.0;
        }
        let headlines = page.donation_headlines();
        if page.donation.is_some() && !headlines.is_empty() {
            let lines: Vec<_> = headlines.iter().map(|l| (l.as_str(), HEADING)).collect();
            self.boxed(&lines, STAMP);
            self.y += 12.0;
        } else {
            for line in headlines {
                self.paragraph(&line, HEADING, RIGHT - LEFT);
            }
        }
        for line in page.purpose_lines() {
            self.paragraph(&line, PLAIN, RIGHT - LEFT);
        }
        self.y += 12.0;
        let recipient = page.recipient_lines();
        let donor = page.donation.is_some();
        let lines: Vec<_> = recipient
            .iter()
            .enumerate()
            .map(|(index, line)| (line.as_str(), if index == 0 { STRONG } else { PLAIN }))
            .collect();
        self.boxed(&lines, if donor { DONOR } else { PARTY });
        self.y += 18.0;

        let notes = if page.notes.is_empty() {
            String::new()
        } else {
            format!("הערות: {}", page.notes)
        };
        self.table(page, &notes);
        if !notes.is_empty() {
            self.y += 18.0;
            self.boxed(&[(&notes, PLAIN)], NOTES);
        }
        self.room(SIGNATURE_HEIGHT);
        self.y += 48.0;
        self.rule(LEFT, SIGNATURE, LINE, INK);
        self.y += GAP;
        self.text("חתימה", PLAIN, LEFT + SIGNATURE, Edge::Right);
    }

    /// The footer of every page: the business, the document and the page number.
    fn footers(&mut self, label: impl Fn(usize, usize) -> String) {
        let count = self.pages.len();
        let pages = std::mem::take(&mut self.pages);
        for (index, shapes) in pages.into_iter().enumerate() {
            self.pages.push(shapes);
            self.y = BOTTOM + GAP * 2.0;
            self.rule(LEFT, RIGHT - LEFT, LINE, BOX_RULE);
            self.y += GAP;
            for line in self.wrap(&label(index + 1, count), SMALL, RIGHT - LEFT) {
                let centre = (LEFT + RIGHT + self.width(&line, SMALL)) / 2.0;
                self.text(&line, SMALL, centre, Edge::Right);
                self.down(SMALL);
            }
        }
    }

    /// One sheet for each page the report was divided into.
    fn lay_out_report(&mut self, report: &ReportSheet) {
        let grid = Grid {
            columns: report.columns,
            pad: REPORT_PAD,
        };
        let titles: Vec<&str> = report.columns.iter().map(|column| column.title).collect();
        let pages = report.pages();
        for (index, page) in pages.iter().enumerate() {
            if index > 0 {
                self.pages.push(Vec::new());
                self.y = MARGIN;
            }
            let meta = [
                (format!("הופק: {}", day(report.date)), PLAIN),
                (format!("עמוד {} מתוך {}", index + 1, pages.len()), STRONG),
            ];
            self.masthead(&meta, &report.seller.name, &report.seller_lines());
            self.y += 9.0;
            self.paragraph(&report.title, TITLE, RIGHT - LEFT);
            for line in &report.details {
                self.paragraph(line, PLAIN, RIGHT - LEFT);
            }
            self.y += 6.0;
            self.table_row(grid, &titles, REPORT_TITLE, HEADER_RULE);
            let brought = page.brought(report.columns);
            let cells: Vec<&str> = brought.iter().map(String::as_str).collect();
            let height = self.row_height(grid, &cells, REPORT_STRONG);
            self.block(LEFT, self.y, RIGHT - LEFT, height - LINE, PANEL);
            self.table_row(grid, &cells, REPORT_STRONG, ROW_RULE);
            for row in page.rows {
                let cells: Vec<&str> = row.cells.iter().map(String::as_str).collect();
                self.table_row(grid, &cells, REPORT_PLAIN, ROW_RULE);
            }
        }
        self.totals(&report.totals);
    }
}

fn blank() -> Result<Layout, StoreError> {
    Ok(Layout {
        regular: Face::load(REGULAR)?,
        bold: Face::load(BOLD)?,
        pages: vec![Vec::new()],
        y: MARGIN,
        lines: Vec::new(),
    })
}

fn laid_out(page: &PrintPage) -> Result<Layout, StoreError> {
    let mut layout = blank()?;
    layout.lay_out(page);
    layout.footers(|number, count| {
        format!(
            "{} · {} · עמוד {number} מתוך {count}",
            page.seller.name, page.title
        )
    });
    Ok(layout)
}

fn laid_out_report(report: &ReportSheet) -> Result<Layout, StoreError> {
    let mut layout = blank()?;
    layout.lay_out_report(report);
    layout.footers(|number, count| report.footer(number, count));
    Ok(layout)
}

/// The lines the PDF of a page draws, in reading order. The PDF itself holds glyphs in visual
/// order, so this is what its text is checked by.
pub fn pdf_lines(page: &PrintPage) -> Result<Vec<String>, StoreError> {
    Ok(laid_out(page)?.lines)
}

/// [`pdf_lines`] for a report, one list per sheet of the PDF.
pub fn pdf_report_lines(report: &ReportSheet) -> Result<Vec<Vec<String>>, StoreError> {
    let layout = laid_out_report(report)?;
    let sheet = |shapes: &Vec<Shape>| {
        let text = |shape: &Shape| match shape {
            Shape::Text { run, .. } => Some(run.text.clone()),
            Shape::Block { .. } => None,
        };
        shapes.iter().filter_map(text).collect()
    };
    Ok(layout.pages.iter().map(sheet).collect())
}

/// Fills a rectangle given by its left, top, width and height.
fn fill(surface: &mut Surface, x: f32, y: f32, width: f32, height: f32) {
    let mut path = PathBuilder::new();
    if let Some(rect) = Rect::from_xywh(x, y, width, height) {
        path.push_rect(rect);
    }
    if let Some(path) = path.finish() {
        surface.draw_path(&path);
    }
}

pub(crate) fn render(page: &PrintPage) -> Result<Vec<u8>, StoreError> {
    draw(&laid_out(page)?)
}

pub(crate) fn render_report(report: &ReportSheet) -> Result<Vec<u8>, StoreError> {
    draw(&laid_out_report(report)?)
}

fn draw(layout: &Layout) -> Result<Vec<u8>, StoreError> {
    let settings = PageSettings::from_wh(WIDTH, HEIGHT)
        .ok_or_else(|| StoreError::Pdf("גודל עמוד לא תקין".to_owned()))?;
    let mut document = Document::new();
    for shapes in &layout.pages {
        let mut sheet = document.start_page_with(settings.clone());
        let mut surface = sheet.surface();
        for shape in shapes {
            let shade = match shape {
                Shape::Text { style, .. } => style.shade,
                Shape::Block { shade, .. } => *shade,
            };
            surface.set_fill(Some(Fill {
                paint: luma::Color::new(shade).into(),
                ..Fill::default()
            }));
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
                Shape::Block {
                    x,
                    y,
                    width,
                    height,
                    ..
                } => fill(&mut surface, *x, *y, *width, *height),
            }
        }
        surface.finish();
        sheet.finish();
    }
    document
        .finish()
        .map_err(|error| StoreError::Pdf(format!("{error:?}")))
}

#[cfg(test)]
mod tests {
    use auden_core::print::{Column, Mark, Recipient, Seller};
    use chrono::NaiveDate;

    use super::*;

    const COLUMNS: &[Column] = &[Column {
        title: "תיאור",
        width: 100,
        numeric: false,
    }];

    fn page(rows: usize) -> PrintPage {
        let mut cells: Vec<Vec<String>> = (1..rows).map(|_| vec!["row".to_owned()]).collect();
        cells.push(vec!["last".to_owned()]);
        PrintPage {
            seller: Seller::default(),
            title: "חשבונית".to_owned(),
            mark: Mark::Original,
            date: NaiveDate::default(),
            cancelled: false,
            recipient: Recipient::default(),
            columns: COLUMNS,
            rows: cells,
            totals: vec![
                ("לפני".to_owned(), "1".to_owned()),
                ("לתשלום".to_owned(), "2".to_owned()),
            ],
            notes: String::new(),
            donation: None,
            settlement: Vec::new(),
            allocation: None,
        }
    }

    fn holds(shapes: &[Shape], wanted: &str) -> bool {
        shapes
            .iter()
            .any(|shape| matches!(shape, Shape::Text { run, .. } if run.text == wanted))
    }

    #[test]
    fn the_totals_stay_with_the_last_row_under_a_header() {
        let mut broke = false;
        for rows in 1..80 {
            let layout = laid_out(&page(rows)).unwrap();
            broke |= layout.pages.len() > 1;
            let totals = layout.pages.iter().find(|p| holds(p, "לתשלום")).unwrap();
            assert!(holds(totals, "last"), "{rows} rows");
            assert!(holds(totals, "תיאור"), "{rows} rows");
        }
        assert!(broke);
    }

    /// FNV-1a, enough to notice a changed byte.
    fn hash(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    #[test]
    fn document_sheets_keep_every_byte() {
        let short = page(3);
        let mut long = page(70);
        long.title = "חשבונית מס מספר 7".to_owned();
        long.seller.name = "נגריית האלון".to_owned();
        long.recipient.name = "מאפיית השכונה".to_owned();
        long.notes = "שולם חלקית".to_owned();
        long.allocation = Some("מספר הקצאה: 123456789".to_owned());
        long.cancelled = true;
        let found: Vec<(u64, u64)> = [short, long]
            .iter()
            .map(|page| {
                let pdf = render(page).unwrap();
                (hash(page.to_html().as_bytes()), hash(&pdf))
            })
            .collect();
        assert_eq!(
            found,
            [
                (8_837_651_571_112_077_905, 166_337_647_443_781_415),
                (7_746_923_050_120_219_636, 13_206_819_066_772_779_430),
            ]
        );
    }
}
