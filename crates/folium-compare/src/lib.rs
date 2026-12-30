//! Compare the text and rendered appearance of PDF pages.
use anyhow::{Context, Result};
use folium_layout::plain_text;
use folium_ocr::Ocr;
use folium_pdf::{Document, looks_same, page_image};
use sha2::{Digest, Sha256};
use std::{borrow::Cow, collections::HashMap};

/// Page indices start at zero. An absent side indicates insertion or deletion.
/// A changed page with no text changes has a visual difference only.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct Change {
    pub before: Option<usize>,
    pub after: Option<usize>,
    pub removed: Vec<String>,
    pub added: Vec<String>,
}

struct Page<'a> {
    size: [f32; 2],
    text: Cow<'a, str>,
    pixels: [u8; 32],
}

fn pages<'a>(doc: &'a Document, ocr: Option<&Ocr>) -> Result<Vec<Page<'a>>> {
    doc.index
        .texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let png = page_image(&doc.source, i)?;
            let size = doc.index.sizes[i];
            let text = match ocr {
                Some(engine) if text.trim().is_empty() => {
                    let lines = engine
                        .recognize(&png, size)
                        .with_context(|| format!("{} ページ目の OCR に失敗しました", i + 1))?;
                    Cow::Owned(plain_text(&lines))
                }
                _ => Cow::Borrowed(text.as_str()),
            };
            let pixels = Sha256::digest(&png).into();
            Ok(Page { size, text, pixels })
        })
        .collect()
}

impl Page<'_> {
    fn same(&self, other: &Self) -> bool {
        self.size == other.size && self.pixels == other.pixels && self.text == other.text
    }

    fn same_text(&self, other: &Self) -> bool {
        self.size == other.size && !self.text.trim().is_empty() && self.text == other.text
    }

    fn score(&self, other: &Self, shared_id: bool) -> usize {
        // Pair as many pages with equal text as possible, then as many with equal pixels, then
        // similar pages. With at most 200 pages, no lower tier adds up to one of a higher tier.
        if self.same(other) {
            202_000
        } else if self.same_text(other) {
            201_000
        } else if !self.text.is_empty() && self.text.lines().next() == other.text.lines().next() {
            3 + usize::from(shared_id)
        } else {
            1 + usize::from(shared_id)
        }
    }
}

// A line found on only one page of each document can distinguish repeated
// forms. Count a repeated line on the same page only once. Never let the
// number of matching lines outweigh an exact page or a shared heading.
fn unique_lines<'a>(pages: &'a [Page<'_>]) -> HashMap<&'a str, Option<usize>> {
    let mut owners = HashMap::new();
    for (i, page) in pages.iter().enumerate() {
        for line in page.text.lines().map(str::trim).filter(|s| !s.is_empty()) {
            owners
                .entry(line)
                .and_modify(|owner| {
                    if *owner != Some(i) {
                        *owner = None;
                    }
                })
                .or_insert(Some(i));
        }
    }
    owners
}

/// Align pages in order by exact match, heading, then distinctive lines.
/// Image-only changes have no line diff. Metadata and unrendered objects are ignored.
pub fn compare(before: &Document, after: &Document) -> Result<Vec<Change>> {
    compare_pages(before, after, None)
}

/// Read pages without native text with the local OCR engine before aligning them.
/// Recognition errors are returned to the caller. Use `compare` for visual-only fallback.
pub fn compare_with_ocr(before: &Document, after: &Document, ocr: &Ocr) -> Result<Vec<Change>> {
    compare_pages(before, after, Some(ocr))
}

fn compare_pages(before: &Document, after: &Document, ocr: Option<&Ocr>) -> Result<Vec<Change>> {
    if before.source == after.source {
        return Ok(Vec::new());
    }
    let left = pages(before, ocr)?;
    let right = pages(after, ocr)?;
    let mut shared = vec![vec![false; right.len()]; left.len()];
    let right_lines = unique_lines(&right);
    for (line, owner) in unique_lines(&left) {
        if let (Some(i), Some(Some(j))) = (owner, right_lines.get(line)) {
            shared[i][*j] = true;
        }
    }
    drop(right_lines);
    let mut scores = vec![vec![0; right.len() + 1]; left.len() + 1];
    for (i, a) in left.iter().enumerate().rev() {
        for (j, b) in right.iter().enumerate().rev() {
            scores[i][j] = (scores[i + 1][j + 1] + a.score(b, shared[i][j]))
                .max(scores[i + 1][j])
                .max(scores[i][j + 1]);
        }
    }
    let mut changes = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < left.len() || j < right.len() {
        let pair = i < left.len()
            && j < right.len()
            && scores[i][j] == scores[i + 1][j + 1] + left[i].score(&right[j], shared[i][j]);
        let delete = !pair && i < left.len() && scores[i][j] == scores[i + 1][j];
        let old = (pair || delete).then_some(i);
        let new = (!delete).then_some(j);
        let same = pair
            && (left[i].same(&right[j])
                || left[i].same_text(&right[j])
                    && looks_same((&before.source, i), (&after.source, j))?);
        if !same {
            let a = old.map_or("", |p| left[p].text.as_ref());
            let b = new.map_or("", |p| right[p].text.as_ref());
            let mut change = Change {
                before: old,
                after: new,
                removed: Vec::new(),
                added: Vec::new(),
            };
            diff(
                &a.lines().collect::<Vec<_>>(),
                &b.lines().collect::<Vec<_>>(),
                &mut change,
            );
            changes.push(change);
        }
        i += usize::from(old.is_some());
        j += usize::from(new.is_some());
    }
    Ok(changes)
}

// Longest common subsequence lengths for each prefix of the second sequence.
fn lengths<'a>(
    a: impl Iterator<Item = &'a &'a str>,
    b: impl ExactSizeIterator<Item = &'a &'a str> + Clone,
) -> Vec<usize> {
    let mut row = vec![0; b.len() + 1];
    for x in a {
        let mut diagonal = 0;
        for (j, y) in b.clone().enumerate() {
            let prev = row[j + 1];
            row[j + 1] = if x == y {
                diagonal + 1
            } else {
                prev.max(row[j])
            };
            diagonal = prev;
        }
    }
    row
}

// Hirschberg splits the line diff using only two rows of scores.
fn diff(mut a: &[&str], mut b: &[&str], change: &mut Change) {
    while !a.is_empty() && a.first() == b.first() {
        a = &a[1..];
        b = &b[1..];
    }
    while !a.is_empty() && a.last() == b.last() {
        a = &a[..a.len() - 1];
        b = &b[..b.len() - 1];
    }
    if a.len() <= 1 || b.is_empty() {
        if let Some(&line) = a.first()
            && let Some(i) = b.iter().position(|x| *x == line)
        {
            change
                .added
                .extend(b[..i].iter().chain(&b[i + 1..]).map(|s| s.to_string()));
            return;
        }
        change.removed.extend(a.iter().map(|s| s.to_string()));
        change.added.extend(b.iter().map(|s| s.to_string()));
        return;
    }
    let (l, r) = a.split_at(a.len() / 2);
    let cut = {
        let prefix = lengths(l.iter(), b.iter());
        let suffix = lengths(r.iter().rev(), b.iter().rev());
        (0..=b.len())
            .max_by_key(|&i| prefix[i] + suffix[b.len() - i])
            .unwrap()
    };
    diff(l, &b[..cut], change);
    diff(r, &b[cut..], change);
}

#[test]
fn separate_edits_leave_repeated_and_unchanged_lines_out_of_the_diff() {
    let mut change = Change {
        before: Some(0),
        after: Some(0),
        added: Vec::new(),
        removed: Vec::new(),
    };
    diff(
        &["100", "Tax", "10", "Tax", "110"],
        &["150", "Tax", "15", "Tax", "165"],
        &mut change,
    );
    assert_eq!(change.removed, ["100", "10", "110"]);
    assert_eq!(change.added, ["150", "15", "165"]);
}
