//! The invisible text over a scanned page, with every character on its own picture.
//!
//! A recognizer tells where a line is, not where its characters are, and leaves out spaces. Spread
//! evenly over the line, they end up beside their pictures, and a redaction of some of them
//! covers the wrong ones. So the line is divided where the picture has gaps.
use crate::{Bounds, fonts, is_column, raster, to_top};
use anyhow::{Context, Result};
use folium_layout::Line;
use reader_core::{Bitmap, Rect};
use reader_ops::{
    edit::{
        Op,
        content::{self, Operation},
        scan::LayerWord,
    },
    pdf::{Obj, doc::EditDoc},
};
use std::{collections::HashMap, ops::Range};

/// Glyphs of a text layer advance half an em, and a font holds this many of them.
const ADVANCE: f64 = 0.5;
const FONT: usize = 255;

/// The box a line is written into, by the corners of its text: top left, top right, bottom
/// right, bottom left. A column is laid on its side, reading downward, because viewers search
/// and copy it as one line only if its characters follow a common baseline.
fn word(line: &Line, size: [f32; 2]) -> LayerWord {
    let [x0, y0, x1, y1] = to_top(line.bounds, size).map(f64::from);
    let quad = if is_column(line.bounds) {
        [[x1, y0], [x1, y1], [x0, y1], [x0, y0]]
    } else {
        [[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
    };
    LayerWord {
        text: line.text.clone(),
        quad,
    }
}

pub fn op(page: usize, lines: &[Line], size: [f32; 2]) -> Op {
    let words = lines.iter().map(|line| word(line, size)).collect();
    Op::AddTextLayer { page, words }
}

/// Move the characters that `op` has just added onto their pictures in `image`, the page as it is
/// shown. A line whose drawing is not as expected stays spread evenly.
pub fn settle(
    doc: &mut EditDoc,
    page: usize,
    lines: &[Line],
    size: [f32; 2],
    image: &Bitmap,
) -> Result<()> {
    let lines: Vec<&Line> = lines.iter().filter(|l| !l.text.trim().is_empty()).collect();
    if lines.is_empty() {
        return Ok(());
    }
    let contents = doc.page(page)?;
    let contents = doc
        .get_dict(contents)
        .and_then(|d| d.get(b"Contents").cloned());
    let Some(Obj::Array(parts)) = contents else {
        return Ok(());
    };
    let Some(&Obj::Ref(added)) = parts.last() else {
        return Ok(());
    };
    let drawn = fonts::decoded(doc, added).context("文字層を読み取れません")?;
    let mut codes = HashMap::new();
    for c in lines.iter().flat_map(|line| line.text.chars()) {
        let next = codes.len();
        codes.entry(c).or_insert((next % FONT + 1) as u8);
    }
    let mut lines = lines.into_iter().peekable();
    let mut out = Vec::new();
    let mut rest = content::parse(&drawn).into_iter().peekable();
    while let Some(operation) = rest.next() {
        if operation.operator != "Tm" {
            out.push(operation);
            continue;
        }
        let mut block = vec![operation];
        while let Some(next) = rest.next_if(|next| !matches!(next.operator.as_str(), "Tm" | "ET")) {
            block.push(next);
        }
        let word = Word::read(&block);
        // Spaces are drawn between the lines that stand side by side.
        let mut space = |word: &Word| {
            word.glyphs.len() == 1 && lines.peek().is_some_and(|line| !word.is(line, &codes))
        };
        if let Some(word) = word.filter(|word| !space(word))
            && let Some(line) = lines.next()
            && word.is(line, &codes)
        {
            let column = is_column(line.bounds);
            let ink = raster::ink_along(image, line.bounds, size, column);
            let shapes: Vec<Shape> = line.text.chars().map(|c| Shape::of(c, column)).collect();
            let spans = divide(&ink, &shapes, cross(image, line.bounds, size, column));
            out.push(block.swap_remove(0));
            word.write(&spans, &mut out);
        } else {
            out.extend(block);
        }
    }
    fonts::replace(doc, added, content::encode(&out));
    Ok(())
}

/// Whether a page has text that is not drawn, as a recognizer leaves it.
pub fn is_on(doc: &EditDoc, page: usize) -> bool {
    let contents = doc
        .page(page)
        .ok()
        .and_then(|at| doc.get_dict(at)?.get(b"Contents").cloned());
    let parts = match contents {
        Some(Obj::Ref(at)) => match doc.get(at) {
            Some(Obj::Array(parts)) => parts,
            _ => vec![Obj::Ref(at)],
        },
        Some(Obj::Array(parts)) => parts,
        _ => Vec::new(),
    };
    parts.iter().any(|part| {
        let Obj::Ref(at) = part else { return false };
        fonts::decoded(doc, *at).is_some_and(|content| {
            content::parse(&content)
                .iter()
                .any(|op| op.operator == "Tr" && matches!(op.operands[..], [Obj::Int(3)]))
        })
    })
}

/// Whether something wider than a ruled line is drawn in this gap between the characters of a line.
pub fn is_written(image: &Bitmap, size: [f32; 2], gap: Rect, column: bool) -> bool {
    let Some(area) = crate::clip(gap, size) else {
        return false;
    };
    let ink = raster::ink_along(image, crate::from_top(area, size), size, column);
    let em = if column {
        area[2] - area[0]
    } else {
        area[3] - area[1]
    } * crate::SCALE;
    ink.iter().filter(|ink| **ink > FAINT).count() as f32 > 0.25 * em
}

/// Whether these characters of one line are too large for their places on the picture, as they are
/// when some between them were not read. The others are then drawn apart, and none of them can be
/// trusted to lie on its own picture.
pub fn has_unread(image: &Bitmap, size: [f32; 2], chars: &[(char, Rect)]) -> bool {
    // In ems. Tried on lines with known gaps: see `a_line_with_unread_characters_is_covered_whole`.
    const WIDER: f32 = 0.2;
    // Of the height of the line.
    const TALLER: f32 = 1.1;
    let Some(all) = chars.iter().map(|c| c.1).reduce(|a, b| a.union(&b)) else {
        return false;
    };
    let Some(area) = crate::clip(all, size) else {
        return false;
    };
    let bounds = crate::from_top(area, size);
    let column = is_column(bounds);
    let ink = raster::ink_along(image, bounds, size, column);
    let sides = |r: &Rect| if column { [r.y0, r.y1] } else { [r.x0, r.x1] };
    let [begin, end] = if column {
        [area[1], area[3]]
    } else {
        [area[0], area[2]]
    };
    let scale = ink.len() as f32 / (end - begin);
    let widths: Vec<(f32, f32)> = chars
        .iter()
        .map(|(c, place)| {
            let [from, to] = sides(place).map(|v| ((v - begin) * scale).round().max(0.) as usize);
            let to = to.min(ink.len());
            let mut drawn = (from..to).filter(|&x| ink[x] > FAINT);
            let first = drawn.next();
            let drawn = first.map_or(0, |first| drawn.last().unwrap_or(first) + 1 - first);
            (drawn as f32, Shape::of(*c, column).width)
        })
        .collect();
    let type_size = |least: f32| {
        let mut ems: Vec<f32> = widths
            .iter()
            .filter(|(_, usual)| *usual >= least)
            .map(|(drawn, usual)| drawn / usual)
            .collect();
        ems.sort_by(f32::total_cmp);
        // Many characters are drawn smaller than their type, such as kana, and few larger.
        (
            ems.len(),
            ems.get(ems.len() * 65 / 100).copied().unwrap_or(0.),
        )
    };
    // The widths of square characters are the same in every font.
    let (squares, em) = type_size(1.);
    let em = if squares < 3 { type_size(0.).1 } else { em };
    em > TALLER * cross(image, bounds, size, column)
        || widths
            .iter()
            .any(|(drawn, usual)| drawn / em - usual > WIDER)
}

/// The height of the line, or the width of the column, in pixels.
fn cross(image: &Bitmap, bounds: Bounds, size: [f32; 2], column: bool) -> f32 {
    let [_, [w, h]] = bounds;
    if column {
        w * image.width as f32 / size[0]
    } else {
        h * image.height as f32 / size[1]
    }
}

/// A line as `op` draws it.
struct Word {
    /// Font and code.
    glyphs: Vec<(Vec<u8>, u8)>,
    size: f64,
    stretch: f64,
}

impl Word {
    fn read(block: &[Operation]) -> Option<Self> {
        let number = |o: &Obj| match o {
            Obj::Int(v) => Some(*v as f64),
            Obj::Real(v) => Some(*v),
            _ => None,
        };
        let mut word = Self {
            glyphs: Vec::new(),
            size: 0.,
            stretch: 0.,
        };
        let mut font = Vec::new();
        for Operation {
            operator, operands, ..
        } in &block[1..]
        {
            match (operator.as_str(), operands.as_slice()) {
                ("Tz", [stretch]) => word.stretch = number(stretch)? / 100.,
                ("Tf", [Obj::Name(name), size]) => {
                    font.clone_from(name);
                    word.size = number(size)?;
                }
                ("Tj", [Obj::Str(codes)]) => {
                    word.glyphs
                        .extend(codes.iter().map(|&code| (font.clone(), code)));
                }
                _ => return None,
            }
        }
        (word.size > 0. && word.stretch > 0. && !word.glyphs.is_empty()).then_some(word)
    }

    fn is(&self, line: &Line, codes: &HashMap<char, u8>) -> bool {
        let wanted = line.text.chars().map(|c| codes[&c]);
        wanted.eq(self.glyphs.iter().map(|glyph| glyph.1))
    }

    /// Draw the glyphs over these parts of the line, each stretched to its own.
    fn write(&self, spans: &[Range<f64>], out: &mut Vec<Operation>) {
        let em = ADVANCE * self.size;
        let length = self.glyphs.len() as f64 * em * self.stretch;
        let mut at = 0.;
        let mut font: Option<&[u8]> = None;
        for ((name, code), span) in self.glyphs.iter().zip(spans) {
            if font != Some(name) {
                let operands = vec![Obj::Name(name.clone()), Obj::Real(self.size)];
                out.push(Operation::new("Tf", operands));
                font = Some(name);
            }
            let (from, to) = (span.start * length, span.end * length);
            let stretch = ((to - from) / em).max(1e-3);
            let back = (at - from) * 1000. / (self.size * stretch);
            out.push(Operation::new("Tz", vec![Obj::Real(stretch * 100.)]));
            let shown = Obj::Array(vec![Obj::Real(back), Obj::Str(vec![*code])]);
            out.push(Operation::new("TJ", vec![shown]));
            at = from + stretch * em;
        }
    }
}

/// What a character looks like along the line.
struct Shape {
    /// How much of the line it usually takes, in ems, and how far it strays from that.
    width: f32,
    give: f32,
    /// How much of its place is drawn on, at least and at most. In a column every gap between two
    /// characters looks the same, and a comma tells which is which.
    ink: Range<f32>,
}

impl Shape {
    fn of(c: char, column: bool) -> Self {
        let half = matches!(c, '!'..='~' | '\u{ff61}'..='\u{ff9f}');
        let width = match c {
            // Letters in a column stand upright in a cell of their own or lie on their side.
            _ if half && column => 0.8,
            ' ' => 0.3,
            'i' | 'j' | 'l' | 'I' | '.' | ',' | ':' | ';' | '\'' | '|' | '!' => 0.3,
            'f' | 'r' | 't' | '(' | ')' | '[' | ']' | '-' | '/' => 0.38,
            'm' | 'w' | 'M' | 'W' | '@' | '%' => 0.88,
            'A'..='Z' => 0.68,
            _ if half => 0.56,
            _ => 1.,
        };
        let (give, ink) = match c {
            // Marks are often set in half their width.
            '、' | '。' | '，' | '．' | '・' => (0.5, FAINT / 2.0..0.08),
            '「' | '」' | '『' | '』' | '（' | '）' | '【' | '】' | '〔' | '〕' => {
                (0.5, FAINT / 2.0..0.15)
            }
            ' ' | '\u{3000}' => (0.5, 0.0..FAINT),
            '一' | 'ー' | '―' | '－' | '〜' | '～' | '：' => (0.25, FAINT..1.),
            // Widths vary more in Latin type than among square characters.
            _ if half => (0.2, FAINT..1.),
            _ => (0.15, 0.08..1.),
        };
        Self { width, give, ink }
    }
}

/// Divide a line into its characters. `ink` tells how much of each pixel along the line is drawn
/// on, `shapes` what the characters usually look like. Returns parts of the line, from 0 to 1.
fn divide(ink: &[f32], shapes: &[Shape], cross: f32) -> Vec<Range<f64>> {
    let all: f32 = shapes.iter().map(|shape| shape.width).sum();
    let natural = ink.len() as f32 / all;
    // Choose the size of the type on a coarse picture of the line, then place on the full one.
    let coarse: Vec<f32> = ink
        .chunks(2)
        .map(|pair| pair.iter().sum::<f32>() / pair.len() as f32)
        .collect();
    // Square characters are hardly wider than the line is high. Without this, a line with missing
    // characters would be read as larger type. Digits alone may fill less of the height.
    let square = shapes.iter().any(|shape| shape.width >= 1.);
    let tallest = cross * if square { 1.2 } else { 1.6 };
    let ems = [1.1, 1., 0.95, 0.9, 0.85, 0.8, 0.75, 0.7]
        .map(|k| k * natural)
        .into_iter()
        .chain([1., 0.9, 0.8, 0.7].map(|k| k * cross))
        .filter(|&em| em >= 4. && em <= (1.1 * natural).min(tallest))
        .filter(|_| ink.iter().any(|&v| v > FAINT));
    let best = ems
        .filter_map(|em| Some((place(&coarse, shapes, em / 2.)?.0, em)))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let placed = best.and_then(|(_, em)| place(ink, shapes, em));
    let Some((_, mut spans)) = placed else {
        // Nothing to go by: keep the proportions of the characters.
        let mut at = 0.;
        let parts = shapes.iter().map(|shape| {
            let from = at;
            at += f64::from(shape.width / all);
            from..at
        });
        return parts.collect();
    };
    take_up(ink, &mut spans);
    let length = ink.len() as f64;
    spans
        .into_iter()
        .map(|span| span.start as f64 / length..span.end as f64 / length)
        .collect()
}

/// Less than this is noise.
const FAINT: f32 = 0.03;

/// The cheapest way to lay characters of this size along the line, and its cost. A character may
/// be wider or narrower than usual, and blank paper may be left between two. Cutting through ink
/// and leaving ink out cost the most.
fn place(ink: &[f32], shapes: &[Shape], em: f32) -> Option<(f32, Vec<Range<usize>>)> {
    const CUT: f32 = 20.;
    const LEFT_OUT: f32 = 8.;
    // A thin stroke can be a whole character, such as 1.
    const STROKE: f32 = 1.;
    const SPECK: f32 = 2. * FAINT;
    const BLANK: f32 = 0.15;
    const UNLIKE: f32 = 2.;
    let length = ink.len();
    let mut sums = Vec::with_capacity(length + 1);
    sums.push(0.);
    for &v in ink {
        sums.push(sums[sums.len() - 1] + v);
    }
    let cut = |x: usize| {
        if x == 0 || x == length {
            0.
        } else {
            CUT * ink[x - 1].min(ink[x])
        }
    };
    let skip = |x: usize| {
        let begins = ink[x] > SPECK && (x == 0 || ink[x - 1] <= SPECK);
        (BLANK + LEFT_OUT * ink[x]) / em + if begins { STROKE } else { 0. }
    };
    let mut costs = vec![0.; length + 1];
    for x in 0..length {
        costs[x + 1] = costs[x] + skip(x);
    }
    // For each character, how many pixels it takes if it ends here. 0 leaves this pixel out.
    let mut steps: Vec<Vec<u16>> = Vec::with_capacity(shapes.len());
    for Shape {
        width,
        give,
        ink: usual,
    } in shapes
    {
        let least = ((0.35 * width * em) as usize).max(1);
        let most = (1.7 * width * em) as usize + 1;
        let mut next = vec![f32::INFINITY; length + 1];
        let mut step = vec![0; length + 1];
        for x in least..=length {
            let skipped = next[x - 1] + skip(x - 1);
            next[x] = skipped;
            for taken in least..=most.min(x) {
                let from = x - taken;
                let odd = (taken as f32 / em - width) / give;
                let drawn = (sums[x] - sums[from]) / taken as f32;
                let unlike = if usual.contains(&drawn) { 0. } else { UNLIKE };
                let cost = costs[from] + odd * odd + cut(from) + cut(x) + unlike;
                if cost < next[x] {
                    next[x] = cost;
                    step[x] = taken as u16;
                }
            }
        }
        costs = next;
        steps.push(step);
    }
    let total = costs[length];
    if !total.is_finite() {
        return None;
    }
    let mut spans = Vec::with_capacity(shapes.len());
    let mut x = length;
    for step in steps.iter().rev() {
        while step[x] == 0 {
            x = x.checked_sub(1)?;
        }
        let from = x - usize::from(step[x]);
        spans.push(from..x);
        x = from;
    }
    spans.reverse();
    Some((total, spans))
}

/// Give ink that belongs to no character, such as one that was not read, to the one beside it, so
/// that it is covered along with it, and close the gaps between the characters.
fn take_up(ink: &[f32], spans: &mut [Range<usize>]) {
    let drawn = |x: usize| ink[x] > FAINT;
    for i in 0..spans.len() {
        let before = if i == 0 { 0 } else { spans[i - 1].end };
        while spans[i].start > before && drawn(spans[i].start - 1) {
            spans[i].start -= 1;
        }
        let left = (before..spans[i].start).rev().find(|&x| drawn(x));
        match (left, i) {
            (Some(_), 0) => spans[0].start = (0..ink.len()).find(|&x| drawn(x)).unwrap_or(0),
            (Some(last), _) => spans[i - 1].end = last + 1,
            (None, _) => {}
        }
    }
    if let Some(last) = spans.last_mut()
        && let Some(end) = (last.end..ink.len()).rev().find(|&x| drawn(x))
    {
        last.end = end + 1;
    }
    // A viewer reads a gap as a space, and then "1 43,000" is no longer the number that was
    // recognized. Blank paper does no harm in an area.
    for i in 1..spans.len() {
        let middle = (spans[i - 1].end + spans[i].start) / 2;
        spans[i - 1].end = middle;
        spans[i].start = middle;
    }
}
