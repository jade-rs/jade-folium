//! Find words that a redaction usually has to cover, one word at a time.
//!
//! These are rules, not a language model: they run at once and everywhere, including the
//! browser. They miss names without a label, a title or a familiar surname near them, so the
//! result is a list for a person to check.
use crate::{
    Bounds, Cell, Pdf, SCALE, cells, clip, drawn_columns, follows, from_top, is_column,
    is_japanese, layer, to_top,
};
use anyhow::{Result, ensure};
use reader_core::{Bitmap, Rect, TextPage};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, hash_map::Entry},
    ops::Range,
    sync::LazyLock,
};
use unicode_normalization::{UnicodeNormalization, char::compose};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Person,
    Company,
    Address,
    PostalCode,
    Phone,
    Email,
    MyNumber,
    CorporateNumber,
    Card,
    BankAccount,
    Date,
    Amount,
}

impl Kind {
    pub const ALL: [Self; 12] = [
        Self::Person,
        Self::Company,
        Self::Address,
        Self::PostalCode,
        Self::Phone,
        Self::Email,
        Self::MyNumber,
        Self::CorporateNumber,
        Self::Card,
        Self::BankAccount,
        Self::Date,
        Self::Amount,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Person => "氏名",
            Self::Company => "会社・団体名",
            Self::Address => "住所",
            Self::PostalCode => "郵便番号",
            Self::Phone => "電話番号",
            Self::Email => "メールアドレス",
            Self::MyNumber => "マイナンバー",
            Self::CorporateNumber => "法人番号",
            Self::Card => "カード番号",
            Self::BankAccount => "口座番号",
            Self::Date => "日付",
            Self::Amount => "金額",
        }
    }
}

/// A word on a page. It has one area for each line it runs over.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Candidate {
    /// Absent for a word that was searched for.
    pub kind: Option<Kind>,
    pub page: usize,
    pub text: String,
    pub areas: Vec<Bounds>,
}

const MAX_MATCHES: usize = 20_000;

impl Pdf {
    /// Names, contacts, numbers, dates and amounts in the text of every page.
    pub fn candidates(&self) -> Result<Vec<Candidate>> {
        let flows = self.flows()?;
        let mut found: Vec<Vec<Found>> = flows.iter().map(|flow| detect(&flow.text)).collect();
        // A name that was recognized once is the same name everywhere else.
        let mut names = BTreeSet::new();
        for (flow, found) in flows.iter().zip(&found) {
            for (kind, range) in found {
                if let Kind::Person | Kind::Company = kind {
                    for name in aliases(*kind, &flow.text[range.clone()]) {
                        names.insert((*kind, name));
                    }
                }
            }
        }
        let mut out = Vec::new();
        for (page, (flow, found)) in flows.iter().zip(&mut found).enumerate() {
            for (kind, name) in &names {
                let hits = flow.find(name).into_iter();
                found.extend(hits.filter(|r| apart(&flow.text, r)).map(|r| (*kind, r)));
            }
            for (kind, range) in without_overlaps(std::mem::take(found)) {
                out.push(flow.candidate(Some(kind), page, range));
            }
        }
        self.cover_unread(&flows, out.iter_mut())?;
        Ok(out)
    }

    /// Every place where the words appear, whatever their width, case, spaces and line breaks.
    pub fn find(&self, words: &str) -> Result<Vec<Candidate>> {
        Ok(self.find_each(&[words.to_owned()])?.remove(0))
    }

    /// `find` for several words, reading the pages once.
    pub fn find_each(&self, words: &[String]) -> Result<Vec<Vec<Candidate>>> {
        let flows = self.flows()?;
        let mut out = words
            .iter()
            .map(|words| {
                let words = fold(words);
                let mut out = Vec::new();
                for (page, flow) in flows.iter().enumerate() {
                    if words.is_empty() {
                        break;
                    }
                    let hits = flow.find(&words).into_iter();
                    out.extend(hits.map(|range| flow.candidate(None, page, range)));
                    ensure!(out.len() <= MAX_MATCHES, "一致する語が多すぎます");
                }
                Ok(out)
            })
            .collect::<Result<Vec<Vec<Candidate>>>>()?;
        self.cover_unread(&flows, out.iter_mut().flatten())?;
        Ok(out)
    }

    /// Where a recognizer has not read all of a line, the places of the others in it are off.
    /// Only the whole line is then sure to cover a word of it.
    fn cover_unread<'a>(
        &self,
        flows: &[Flow],
        found: impl Iterator<Item = &'a mut Candidate>,
    ) -> Result<()> {
        let doc = self.edit()?;
        let mut lines: HashMap<usize, Vec<Rect>> = HashMap::new();
        for candidate in found {
            let page = candidate.page;
            let lines = match lines.entry(page) {
                Entry::Occupied(lines) => lines.into_mut(),
                Entry::Vacant(lines) => lines.insert(if layer::is_on(&doc, page) {
                    flows[page].unread(&self.render(page, SCALE)?)
                } else {
                    Vec::new()
                }),
            };
            let size = self.sizes[page];
            for area in &mut candidate.areas {
                let [x0, y0, x1, y1] = to_top(*area, size);
                let middle = [(x0 + x1) / 2., (y0 + y1) / 2.];
                let inside = |line: &&Rect| {
                    (line.x0..=line.x1).contains(&middle[0])
                        && (line.y0..=line.y1).contains(&middle[1])
                };
                if let Some(line) = lines.iter().find(inside).and_then(|line| clip(*line, size)) {
                    *area = from_top(line, size);
                }
            }
        }
        Ok(())
    }

    fn flows(&self) -> Result<Vec<Flow>> {
        let doc = self.edit()?;
        let pages = self.sizes.iter().enumerate();
        pages
            .map(|(page, &size)| {
                let columns = drawn_columns(&doc, page);
                Ok(Flow::new(&*self.doc.text_page(page)?, size, &columns))
            })
            .collect()
    }
}

/// The words of each kind in a piece of text that has no page, such as a recognized line.
pub fn kinds_in(text: &str) -> Vec<(Kind, String)> {
    let mut plain = String::with_capacity(text.len());
    for c in text.chars() {
        push_plain(&mut plain, c);
    }
    let found = without_overlaps(detect(&plain)).into_iter();
    found
        .map(|(kind, range)| (kind, plain[range].to_owned()))
        .collect()
}

/// A form for comparing text: one width, one case, no spaces.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        push_plain(&mut out, c);
    }
    out.retain(|c| !c.is_whitespace());
    out.to_lowercase()
}

/// Add a character in its usual form. A dash of any kind is a hyphen. Returns whether it became
/// part of the character before it, as the voicing mark of half-width kana does.
fn push_plain(out: &mut String, c: char) -> bool {
    if let '\u{3099}' | '\u{309a}' | 'ﾞ' | 'ﾟ' = c {
        let mark = if matches!(c, '\u{3099}' | 'ﾞ') {
            '\u{3099}'
        } else {
            '\u{309a}'
        };
        if let Some(whole) = out.chars().next_back().and_then(|last| compose(last, mark)) {
            out.pop();
            out.push(whole);
            return true;
        }
    }
    match c {
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{ff0d}' | '\u{fe63}' => out.push('-'),
        '\u{ad}' | '\u{200b}' | '\u{feff}' => {}
        _ => out.extend(c.nfkc()),
    }
    false
}

/// The text of a page in reading order and in its usual form. A sentence that wraps is one line.
struct Flow {
    text: String,
    /// Where each character came from: its byte offset, its cell, and its character on the page.
    from: Vec<(usize, usize, usize)>,
    chars: Vec<(char, Rect)>,
    /// The characters of each cell.
    cells: Vec<Vec<usize>>,
    /// Line breaks with the next line close by, where a word can go on.
    close: BTreeSet<usize>,
    size: [f32; 2],
}

impl Flow {
    fn new(page: &TextPage, size: [f32; 2], columns: &[Vec<Rect>]) -> Self {
        let cells = cells(page, size, columns);
        let mut text = String::new();
        let mut from = Vec::new();
        let mut close = BTreeSet::new();
        for (at, cell) in cells.iter().enumerate() {
            if at > 0 {
                match joint(&cells[at - 1], cell) {
                    Some("") => {}
                    Some(space) => text.push_str(space),
                    None => {
                        if beside(&cells[at - 1], cell) {
                            close.insert(text.len());
                        }
                        text.push('\n')
                    }
                }
            }
            for &i in &cell.chars {
                let start = text.len();
                if !push_plain(&mut text, page.chars[i].c) {
                    from.push((start, at, i));
                } else {
                    // The mark shares its letter's place, and its own box is covered with it.
                    let letter = from.last().map_or(0, |f: &(usize, usize, usize)| f.0);
                    from.push((letter, at, i));
                }
            }
        }
        Self {
            text,
            from,
            close,
            chars: page.chars.iter().map(|c| (c.c, c.quad.bbox())).collect(),
            cells: cells.into_iter().map(|cell| cell.chars).collect(),
            size,
        }
    }

    fn candidate(&self, kind: Option<Kind>, page: usize, range: Range<usize>) -> Candidate {
        // A character can stand for several, such as ㈱: cover it if any part of it is meant.
        let first = self.from.partition_point(|f| f.0 <= range.start);
        let start = first.checked_sub(1).map_or(0, |i| self.from[i].0);
        let begin = self.from.partition_point(|f| f.0 < start);
        let end = self.from.partition_point(|f| f.0 < range.end);
        let mut areas: Vec<(usize, Rect)> = Vec::new();
        for &(_, cell, i) in &self.from[begin..end] {
            let area = self.chars[i].1;
            match areas.last_mut() {
                Some((at, all)) if *at == cell => *all = all.union(&area),
                _ => areas.push((cell, area)),
            }
        }
        Candidate {
            kind,
            page,
            text: self.text[range].to_owned(),
            areas: areas
                .into_iter()
                .filter_map(|(_, area)| Some(from_top(clip(area, self.size)?, self.size)))
                .collect(),
        }
    }

    /// The lines of which not every character was read. Characters that are missing can leave a gap
    /// at which the line falls apart, so its pieces are judged and covered together.
    fn unread(&self, image: &Bitmap) -> Vec<Rect> {
        // In ems: wider than the spaces in a line, and than the gap of a few characters.
        const APART: f32 = 4.;
        struct Line {
            column: bool,
            area: Rect,
            chars: Vec<(char, Rect)>,
            gaps: Vec<Rect>,
        }
        let mut pieces: Vec<Line> = (self.cells.iter())
            .filter_map(|cell| {
                let chars = cell.iter().map(|&i| self.chars[i]);
                let chars: Vec<_> = chars.filter(|c| !c.0.is_whitespace()).collect();
                let area = chars.iter().map(|c| c.1).reduce(|a, b| a.union(&b))?;
                Some(Line {
                    column: is_column(from_top(clip(area, self.size)?, self.size)),
                    area,
                    chars,
                    gaps: Vec::new(),
                })
            })
            .collect();
        pieces.sort_by(|a, b| {
            let start = |l: &Line| if l.column { l.area.y0 } else { l.area.x0 };
            start(a).total_cmp(&start(b))
        });
        // From and to along the line, then across it.
        let sides = |column: bool, r: &Rect| {
            if column {
                [r.y0, r.y1, r.x0, r.x1]
            } else {
                [r.x0, r.x1, r.y0, r.y1]
            }
        };
        let mut lines: Vec<Line> = Vec::new();
        for piece in pieces {
            let [from, _, low, high] = sides(piece.column, &piece.area);
            let before = lines.iter_mut().rev().find(|line| {
                let [_, to, top, bottom] = sides(line.column, &line.area);
                let em = (bottom - top).min(high - low);
                line.column == piece.column
                    && bottom.min(high) - top.max(low) >= 0.5 * em
                    && from - to <= APART * em
            });
            let Some(line) = before else {
                lines.push(piece);
                continue;
            };
            let [_, to, top, bottom] = sides(line.column, &line.area);
            if from > to {
                let (top, bottom) = (top.max(low), bottom.min(high));
                line.gaps.push(if piece.column {
                    Rect::new(top, to, bottom, from)
                } else {
                    Rect::new(to, top, from, bottom)
                });
            }
            line.area = line.area.union(&piece.area);
            line.chars.extend(piece.chars);
        }
        lines.retain(|line| {
            layer::has_unread(image, self.size, &line.chars)
                || (line.gaps.iter())
                    .any(|gap| layer::is_written(image, self.size, *gap, line.column))
        });
        lines.into_iter().map(|line| line.area).collect()
    }

    /// Places of already folded words.
    fn find(&self, words: &str) -> Vec<Range<usize>> {
        let mut plain = String::with_capacity(self.text.len());
        let mut at = Vec::with_capacity(self.text.len());
        // One or two characters meet by chance at the ends of lines.
        let long = words.chars().count() >= 3;
        for (i, c) in self.text.char_indices() {
            if long && self.close.contains(&i) {
                continue;
            }
            // Any other line that does not wrap ends the text before it.
            if c == '\n' || !c.is_whitespace() {
                for low in c.to_lowercase() {
                    plain.push(low);
                    at.resize(plain.len(), i..i + c.len_utf8());
                }
            }
        }
        plain
            .match_indices(words)
            .map(|(i, word)| at[i].start..at[i + word.len() - 1].end)
            .collect()
    }
}

/// What to put between two cells when the second continues the sentence of the first.
fn joint(a: &Cell, b: &Cell) -> Option<&'static str> {
    let ([[ax, ay], [aw, ah]], [[bx, by], [bw, bh]]) = (a.line.bounds, b.line.bounds);
    // Names and headings are often spread over the width of their field: 山　田　太　郎.
    let short = |word: Option<&str>| {
        word.is_some_and(|word| word.chars().count() <= 3 && word.chars().all(is_japanese))
    };
    let (em, gap) = (ah.max(bh), bx - ax - aw);
    if (ay - by).abs() <= 0.3 * em
        && (0. ..=4. * em).contains(&gap)
        && short(a.line.text.split_whitespace().next_back())
        && short(b.line.text.split_whitespace().next())
    {
        return Some(" ");
    }
    let wraps = if is_column(a.line.bounds) && is_column(b.line.bounds) {
        let em = aw.max(bw);
        (0. ..3. * em).contains(&(ax - bx))
            && ay <= by + em
            && (ay + ah - by - bh).abs() <= 2.3 * em
    } else {
        // A line that wraps is as long as the column. A shorter one ends there.
        follows(&a.line, &b.line) && ax + aw >= bx + bw - 1.5 * ah.max(bh)
    };
    let latin = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    wraps.then(|| {
        let broken = latin(a.line.text.chars().next_back()) && latin(b.line.text.chars().next());
        if broken { " " } else { "" }
    })
}

/// Whether the second cell is near enough to go on with a word of the first, as in a narrow table
/// cell or a note set in two small lines. Numbers beside each other are numbers of their own.
fn beside(a: &Cell, b: &Cell) -> bool {
    let ([[ax, ay], [aw, ah]], [[bx, by], [bw, bh]]) = (a.line.bounds, b.line.bounds);
    let em = aw.min(ah).max(bw.min(bh));
    let apart = |a: f32, along: f32, b: f32, blong: f32| (b - a - along).max(a - b - blong);
    let number = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric());
    apart(ax, aw, bx, bw) <= 1.5 * em
        && apart(ay, ah, by, bh) <= 1.5 * em
        && !(number(a.line.text.chars().next_back()) && number(b.line.text.chars().next()))
}

type Found = (Kind, Range<usize>);

/// Keep the longest of the words that overlap. Between equals, the first kind found wins.
fn without_overlaps(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by_key(|(_, range)| std::cmp::Reverse(range.len()));
    let mut kept: Vec<Found> = Vec::new();
    for (kind, range) in found {
        if kept
            .iter()
            .all(|(_, k)| range.end <= k.start || k.end <= range.start)
        {
            kept.push((kind, range));
        }
    }
    kept.sort_by_key(|(_, range)| range.start);
    kept
}

// Character classes are written out: the regex crate's Unicode tables would add to the download.
const HAN: &str = "一-龯々〆ヶ";
const KATA: &str = "ァ-ヺー";
const PREFECTURE: &str = "(?:北海道|東京都|京都府|大阪府|(?:青森|岩手|宮城|秋田|山形|福島|茨城|栃木|群馬|埼玉|千葉|神奈川|新潟|富山|石川|福井|山梨|長野|岐阜|静岡|愛知|三重|滋賀|兵庫|奈良|和歌山|鳥取|島根|岡山|広島|山口|徳島|香川|愛媛|高知|福岡|佐賀|長崎|熊本|大分|宮崎|鹿児島|沖縄)県)";
const SURNAMES: &str = "佐藤|鈴木|高橋|田中|伊藤|渡辺|渡邊|渡邉|山本|中村|小林|加藤|吉田|山田|佐々木|山口|松本|井上|木村|斎藤|斉藤|齋藤|清水|山崎|山﨑|阿部|森|池田|橋本|石川|山下|小川|石井|長谷川|後藤|岡田|近藤|前田|藤田|遠藤|青木|坂本|村上|太田|金子|藤井|福田|西村|三浦|竹内|中川|岡本|松田|原田|中野|小野|田村|藤原|中山|石田|小島|和田|森田|内田|柴田|酒井|原|高木|横山|安藤|宮崎|上田|島田|工藤|大野|宮本|杉山|今井|丸山|増田|高田|村田|平野|大塚|菅原|武田|新井|小山|野口|桜井|千葉|岩崎|佐野|谷口|上野|松井|河野|市川|渡部|野村|菊地|菊池|木下|樋口|秋山|水野|古川|小松|望月|吉川|山内|久保|北村|飯田|川口|熊谷|大久保|東|浅野|平田|中田|関口|川村|馬場|星野|松尾|服部|荒木|川上|中島|川崎|本田|大西|菅野|福島|永井|矢野|西田|広瀬|吉村|岩田|片山|萩原|栗原|本間|黒田|中西|小池|大橋|関|堀|林|高野|伊東|五十嵐|榎本|黒木|成田|石原|西川|須藤|内藤|岩本|大島|土屋|早川|八木|安田|荒井|堀内|松岡|辻|三宅|宮田|大谷|小田|小泉|松村|今村|尾崎|白石|田口|川島|岡崎|篠原|奥村|根本|森本|津田|大石|片岡|中井|久保田|牧野";

fn rule(pattern: &str) -> Regex {
    let pattern = pattern
        .replace("GIVEN", "(?:[HAN]{1,4}|[ぁ-ゖ]{2,5}|[ァ-ヺー]{1,6})")
        .replace("HAN", HAN)
        .replace("KATA", KATA)
        .replace("PREF", PREFECTURE)
        .replace("SURNAME", SURNAMES)
        // 令和八年 and 金三百万円 are as common as digits in contracts.
        .replace("NUM", "[0-9〇零一二三四五六七八九十百千]");
    Regex::new(&pattern).unwrap()
}

macro_rules! rules {
    ($($name:ident = $pattern:expr;)*) => {
        $(static $name: LazyLock<Regex> = LazyLock::new(|| rule($pattern));)*
    };
}

rules! {
    EMAIL = r"[A-Za-z0-9_!#$%&'*+/=?^`{|}~.-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,63}";
    PHONE = r"(?:\+81[- ]?(?:\(0\))?[0-9]{1,4}|\(0[0-9]{1,4}\)|0[0-9]{1,4})[-ー() ]{1,2}[0-9]{1,4}[-ー() ]{1,2}[0-9]{3,4}";
    PLAIN_PHONE = r"0[5789]0[0-9]{8}";
    LABELED_PHONE = r"(?:電話|TEL|Tel|tel|FAX|Fax|fax|ファックス|携帯)(?:番号)?[: .\n]{0,3}(0[0-9]{9,10})";
    POSTAL = r"(?:〒 ?|郵便番号[: \n]{0,3})([0-9]{3}[-ー]?[0-9]{4})|([0-9]{3}[-ー][0-9]{4}) *\n?PREF";
    DIGITS = r"T?[0-9]{1,16}(?:[- ][0-9]{1,6}){0,4}";
    ACCOUNT = r"(?:(?:普通|当座|貯蓄)(?:預金)?(?:口座)?|口座)(?:番号)?[: )\n]{0,3}([0-9]{6,8})";
    DATE = r"(?:(?:明治|大正|昭和|平成|令和) ?(?:元|NUM{1,3})|[0-9]{4}|[一二][〇零一二三四五六七八九]{3}) ?年 ?(NUM{1,2}) ?月(?: ?(NUM{1,3}|末) ?日)?";
    SHORT_DATE = r"(?:(?:19|20)[0-9]{2}|[MTSHR] ?[0-9]{1,2})(?:/ ?([0-9]{1,2})/ ?|\. ?([0-9]{1,2})\. ?|- ?([0-9]{1,2})- ?)([0-9]{1,2})";
    MONTH_DAY = r"(NUM{1,2}) ?月 ?(NUM{1,3}) ?日";
    AMOUNT = r"[0-9][0-9,]*(?:\.[0-9]+)? ?(?:(?:[十百千]?[万億兆]|[百千]) ?(?:[0-9][0-9,]* ?[万億]? ?)?)*(?:円|米ドル|ドル|ユーロ|USD|JPY|EUR)|(?:US)?[¥\\$€] ?[0-9][0-9,]*(?:\.[0-9]+)?";
    KANJI_AMOUNT = r"[一二三四五六七八九十百千万億兆〇零壱弐参拾佰仟萬 ]{2,24}[円圓]";
    ADDRESS = r"(?:PREF ?)?(?:(?:さいたま|つくば|つくばみらい|いわき|ひたちなか|かすみがうら|みどり|さくら|ふじみ野|あきる野|いすみ|みよし|あま|いなべ|たつの|南あわじ|うきは|みやま|[HANKATA]{1,6}?)[市郡区町村] ?){1,3}(?:[HANKATAぁ-ゖ0-9 ]{0,20}?)NUM{1,5}(?: ?(?:丁目|番地|番町|番|号|条|線|の|-|ー|[東西南北]) ?NUM{0,5}){1,8}";
    BUILDING = r"^ ?[HANKATAA-Za-z0-9・]{2,20}(?:ビルディング|ビル|タワー|マンション|ハイツ|コーポ|荘|館|棟|ハウス|レジデンス|プラザ|センター)(?: ?[東西南北]館)?|^ ?[0-9A-Z]{1,5}(?:号室|階|F)";
    LABELED_ADDRESS = r"(?:^|\n)(?:現?住所|所在地|本店(?:所在地)?|本籍)(?: *[:\n] *| +)([^\n]{5,80})";
    NAME_LABEL = r"(?:(?:代表者?|担当者?|申請者|申込者|契約者|患者|受診者|被保険者|保護者|責任者|連絡者|受取人|名義人|所有者|使用者|本人)(?:氏名|名)?|(?:お|ご)?(?:氏名|名前)|口座名義|フリガナ|ふりがな|作成者|起案者|承認者)(?:\([^)\n]{1,8}\))?(?: *[:\n] *| +)";
    TITLE = r"(?:代表取締役(?:社長|会長)?|代表理事|代表社員|業務執行社員|代表執行役|取締役(?:社長|会長)?|執行役員|監査役|理事長|社長|会長|専務|常務|支店長|支社長|所長|工場長|部長|課長|係長|主任|弁護士|弁理士|税理士|公認会計士|司法書士|行政書士|社会保険労務士|医師|院長|裁判官|裁判所書記官|原告|被告|債権者|債務者|申立人|相手方|証人) *[: ] *";
    NAME = r"^(?:[HAN]{1,4} ?GIVEN|[ぁ-ゖー]{2,6} [ぁ-ゖー]{2,6}|[KATA・]{2,10}(?: [KATA・]{2,10})?|[A-Z][A-Za-z'.-]+(?: [A-Z][A-Za-z'.-]*){1,3})";
    HONORIFIC = r"([HAN]{1,4} GIVEN|[HAN]{2,6}|[KATA]{2,8}(?: [KATA]{2,8})?) ?(?:様|殿|氏|さん|先生)";
    SURNAME_GIVEN = r"(?:SURNAME) GIVEN";
    FORM = r"株式会社|有限会社|合同会社|合資会社|合名会社|\((?:株|有|同|資|名|財|社|医|学|福|宗)\)|(?:一般|公益|特例)?(?:社団|財団)法人|特定非営利活動法人|NPO法人|医療法人(?:社団|財団)?|学校法人|社会福祉法人|宗教法人|国立大学法人|独立行政法人|弁護士法人|税理士法人|監査法人|協同組合";
    LATIN_COMPANY = r"[A-Z][A-Za-z0-9&.'-]*(?: (?:[A-Z&][A-Za-z0-9&.'-]*|of|and|the)){0,5}?,? ?(?:Co\., ?Ltd\.?|Inc\.?|Corporation|Corp\.?|LLC|L\.L\.C\.|Ltd\.?|K\.K\.|GmbH|PLC)";
}

fn detect(text: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let before = |at: usize| text[..at].chars().next_back();
    let after = |at: usize| text[at..].chars().next();
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    // Part of a longer number or code.
    let inner = |r: &Range<usize>| {
        let joined = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '-');
        joined(before(r.start)) || joined(after(r.end))
    };

    // 山田 さくらは: the particle is not part of the name.
    let without_particle = |r: Range<usize>| {
        let name = &text[r.clone()];
        let kana = name.chars().rev().take_while(|&c| is_hiragana(c)).count();
        let particle = kana >= 3 && name.ends_with(['は', 'が', 'を', 'に', 'へ']);
        r.start..r.end - if particle { 'は'.len_utf8() } else { 0 }
    };

    out.extend(EMAIL.find_iter(text).map(|m| (Kind::Email, m.range())));

    for m in PHONE.find_iter(text) {
        let digits = m.as_str().chars().filter(char::is_ascii_digit).count();
        let abroad = m.as_str().starts_with('+');
        let length = if abroad { 11..=13 } else { 10..=11 };
        if length.contains(&digits) && !inner(&m.range()) {
            out.push((Kind::Phone, m.range()));
        }
    }
    out.extend(
        PLAIN_PHONE
            .find_iter(text)
            .filter(|m| !inner(&m.range()))
            .map(|m| (Kind::Phone, m.range())),
    );
    out.extend(
        group(&LABELED_PHONE, text)
            .filter(|r| !digit(after(r.end)))
            .map(|r| (Kind::Phone, r)),
    );
    out.extend(
        group(&POSTAL, text)
            .filter(|r| !digit(after(r.end)))
            .map(|r| (Kind::PostalCode, r)),
    );
    out.extend(
        group(&ACCOUNT, text)
            .filter(|r| !digit(after(r.end)))
            .map(|r| (Kind::BankAccount, r)),
    );

    for m in DIGITS.find_iter(text) {
        if inner(&m.range()) {
            continue;
        }
        let digits: Vec<u32> = m.as_str().chars().filter_map(|c| c.to_digit(10)).collect();
        let label = &text[floor(text, m.start().saturating_sub(40))..m.start()];
        let labeled = |words: &[&str]| words.iter().any(|w| label.contains(w));
        let kind = match digits.len() {
            13 if is_corporate_number(&digits) => Kind::CorporateNumber,
            12 if labeled(&["個人番号", "マイナンバー"]) || is_my_number(&digits) => {
                Kind::MyNumber
            }
            14..=16 if is_card(&digits) => Kind::Card,
            _ => continue,
        };
        out.push((kind, m.range()));
    }

    for c in DATE.captures_iter(text) {
        if in_calendar(&c[1], c.get(2).map(|d| d.as_str())) {
            out.push((Kind::Date, c.get(0).unwrap().range()));
        }
    }
    for c in SHORT_DATE.captures_iter(text) {
        let range = c.get(0).unwrap().range();
        let month = (1..=3).find_map(|i| c.get(i)).unwrap().as_str();
        if !inner(&range) && in_calendar(month, Some(&c[4])) {
            out.push((Kind::Date, range));
        }
    }
    for c in MONTH_DAY.captures_iter(text) {
        let range = c.get(0).unwrap().range();
        if !digit(before(range.start)) && in_calendar(&c[1], Some(&c[2])) {
            out.push((Kind::Date, range));
        }
    }

    for m in AMOUNT.find_iter(text) {
        if !digit(before(m.start())) && !digit(after(m.end())) {
            out.push((Kind::Amount, m.range()));
        }
    }
    for m in KANJI_AMOUNT.find_iter(text) {
        let lead = m.as_str().len() - m.as_str().trim_start().len();
        out.push((Kind::Amount, m.start() + lead..m.end()));
    }

    for m in ADDRESS.find_iter(text) {
        let value = m.as_str().trim_end();
        let known = value.starts_with("北海道") || value.contains(['都', '府', '県']);
        let numbered =
            ["丁目", "番", "号"].iter().any(|w| value.contains(w)) || value.contains('-');
        let start = before(m.start()).is_none_or(|c| !is_han(c) && !is_katakana(c));
        if (known || numbered) && start {
            // A particle after the last number is part of the sentence.
            let value = value.trim_end_matches(['の', '-', 'ー', ' ']);
            let mut end = m.start() + value.len();
            for _ in 0..2 {
                end += BUILDING.find(&text[end..]).map_or(0, |b| b.len());
            }
            out.push((Kind::Address, m.start()..end));
        }
    }
    out.extend(group(&LABELED_ADDRESS, text).map(|r| (Kind::Address, trim(text, r))));

    let mut name_after = |at: usize| {
        let Some(m) = NAME.find(&text[at..]) else {
            return;
        };
        let mut end = at + m.end();
        for tail in ["様", "殿", "氏", "先生", "さん"] {
            if m.as_str().ends_with(tail) {
                end -= tail.len();
            }
        }
        let range = without_particle(trim(text, at..end));
        let whole = after(at + m.end()).is_none_or(|c| !is_han(c) && !is_katakana(c));
        if whole && is_name(&text[range.clone()]) {
            out.push((Kind::Person, range));
        }
    };
    for m in NAME_LABEL.find_iter(text) {
        name_after(m.end());
    }
    for m in TITLE.find_iter(text) {
        name_after(m.end());
    }
    for c in HONORIFIC.captures_iter(text) {
        let name = c.get(1).unwrap();
        let end = c.get(0).unwrap().end();
        let start = before(name.start()).is_none_or(|c| !is_han(c) && !is_katakana(c));
        // 様式, 氏名 and 殿下 only begin like an honorific.
        if start && after(end).is_none_or(|c| !is_han(c)) && is_name(name.as_str()) {
            out.push((Kind::Person, name.range()));
        }
    }
    for m in SURNAME_GIVEN.find_iter(text) {
        let free = |c: Option<char>| c.is_none_or(|c| !is_han(c));
        if free(before(m.start())) && free(after(m.end())) && is_name(m.as_str()) {
            out.push((Kind::Person, without_particle(m.range())));
        }
    }

    for m in FORM.find_iter(text) {
        if let Some(range) = company(text, m.range()) {
            out.push((Kind::Company, range));
        }
    }
    out.extend(
        LATIN_COMPANY
            .find_iter(text)
            .filter(|m| !after(m.end()).is_some_and(|c| c.is_ascii_alphanumeric()))
            .map(|m| (Kind::Company, m.range())),
    );
    out
}

/// The first group that matched, for each match.
fn group<'a>(rule: &'a Regex, text: &'a str) -> impl Iterator<Item = Range<usize>> + 'a {
    rule.captures_iter(text)
        .filter_map(|c| c.iter().skip(1).flatten().next().map(|m| m.range()))
}

fn floor(text: &str, mut at: usize) -> usize {
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn trim(text: &str, range: Range<usize>) -> Range<usize> {
    let part = &text[range.clone()];
    let start = range.start + part.len() - part.trim_start().len();
    start..start + part.trim().len()
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{4e00}'..='\u{9fff}' | '々' | '〆' | 'ヶ')
}

fn is_katakana(c: char) -> bool {
    matches!(c, 'ァ'..='ヺ' | 'ー')
}

fn is_hiragana(c: char) -> bool {
    matches!(c, 'ぁ'..='ゖ')
}

/// Words that stand where a name would.
fn is_name(text: &str) -> bool {
    const OTHERS: [&str; 34] = [
        "各位",
        "皆",
        "お客",
        "顧客",
        "貴社",
        "御社",
        "当社",
        "弊社",
        "住所",
        "電話",
        "氏名",
        "名前",
        "会社",
        "法人",
        "部署",
        "役職",
        "所属",
        "同上",
        "未定",
        "なし",
        "記入",
        "印",
        "担当",
        "代表",
        "関係",
        "保護者",
        "患者",
        "利用者",
        "契約",
        "株式",
        "委員",
        "生年",
        "番号",
        "年齢",
    ];
    // 仕様, 同様 and 模様 are words of their own.
    let ends = [
        '仕', '同', '模', '有', '多', '異', '両', '文', '外', '王', '神', '仏', '御', '宮',
    ];
    let letters = text.chars().filter(|c| !c.is_whitespace()).count();
    letters >= 2 && !text.ends_with(ends) && !OTHERS.iter().any(|w| text.contains(w))
}

/// The whole name around a legal form, which stands before or after it.
fn company(text: &str, form: Range<usize>) -> Option<Range<usize>> {
    const ROLES: [&str; 25] = [
        "売主",
        "買主",
        "貸主",
        "借主",
        "甲",
        "乙",
        "丙",
        "委託者",
        "受託者",
        "発注者",
        "受注者",
        "債権者",
        "債務者",
        "開示者",
        "受領者",
        "原告",
        "被告",
        "会社名",
        "商号",
        "親会社",
        "子会社",
        "旧",
        "元",
        "申請者",
        "請求先",
    ];
    let part = |c: char| {
        is_han(c) || is_katakana(c) || c.is_ascii_alphanumeric() || matches!(c, '・' | '&' | '-')
    };
    let run = |s: &str| -> usize { s.chars().take_while(|&c| part(c)).map(char::len_utf8).sum() };
    let left: usize = text[..form.start]
        .chars()
        .rev()
        .take_while(|&c| part(c))
        .map(char::len_utf8)
        .sum();
    let owner = &text[form.start - left..form.start];
    if !owner.is_empty() && !ROLES.contains(&owner) {
        return Some(form.start - left..form.end);
    }
    let rest = &text[form.end..];
    let gap = rest.len() - rest.trim_start_matches(' ').len();
    let rest = &rest[gap..];
    let mut length = run(rest);
    let kana: usize = rest[length..]
        .chars()
        .take_while(|&c| is_hiragana(c))
        .map(char::len_utf8)
        .sum();
    if length == 0 && kana > 0 {
        // 株式会社さくらは: the last letters may be a particle, and the name may be mixed.
        let word = &rest[..kana];
        let cut = [
            "から", "より", "は", "が", "の", "に", "を", "と", "へ", "で", "も",
        ]
        .iter()
        .find(|p| word.ends_with(**p))
        .map_or(kana, |p| kana - p.len());
        length = if cut == kana {
            kana + run(&rest[kana..])
        } else {
            cut
        };
    }
    (rest[..length].chars().count() >= 2).then(|| form.start..form.end + gap + length)
}

/// Shorter ways to write a name that was found, folded.
fn aliases(kind: Kind, name: &str) -> Vec<String> {
    let mut out = vec![fold(name)];
    match kind {
        // 佐藤 in 佐藤 太郎.
        Kind::Person => out.extend(name.split_once(' ').map(|(surname, _)| fold(surname))),
        // 青葉 in 株式会社青葉.
        _ => out.push(fold(&FORM.replace_all(name, ""))),
    }
    out.retain(|name| name.chars().count() >= 2);
    out
}

/// Whether the word is not part of a longer one.
fn apart(text: &str, range: &Range<usize>) -> bool {
    let joins = |a: Option<char>, b: Option<char>| {
        let (Some(a), Some(b)) = (a, b) else {
            return false;
        };
        is_han(a) && is_han(b)
            || is_katakana(a) && is_katakana(b)
            || a.is_ascii_alphanumeric() && b.is_ascii_alphanumeric()
    };
    let word = &text[range.clone()];
    let honored = ["様", "殿", "氏", "先生"]
        .iter()
        .any(|h| text[range.end..].starts_with(h));
    !joins(text[..range.start].chars().next_back(), word.chars().next())
        && (honored || !joins(word.chars().next_back(), text[range.end..].chars().next()))
}

fn number(text: &str) -> Option<u32> {
    if let Ok(value) = text.parse() {
        return Some(value);
    }
    let mut value = 0;
    let mut last = 0;
    for c in text.chars() {
        if c == '十' {
            value += last.max(1) * 10;
            last = 0;
        } else {
            let digit = "〇一二三四五六七八九".chars().position(|d| d == c)?;
            last = last * 10 + digit as u32;
        }
    }
    Some(value + last)
}

fn in_calendar(month: &str, day: Option<&str>) -> bool {
    number(month).is_some_and(|m| (1..=12).contains(&m))
        && day.is_none_or(|d| d == "末" || number(d).is_some_and(|d| (1..=31).contains(&d)))
}

/// The check digit of 行政手続における特定の個人を識別するための番号, the last of twelve.
fn is_my_number(digits: &[u32]) -> bool {
    let sum: u32 = digits[..11]
        .iter()
        .rev()
        .zip([2, 3, 4, 5, 6, 7, 2, 3, 4, 5, 6])
        .map(|(d, weight)| d * weight)
        .sum();
    let check = match sum % 11 {
        0 | 1 => 0,
        rest => 11 - rest,
    };
    check == digits[11]
}

/// The check digit of 法人番号 comes first.
fn is_corporate_number(digits: &[u32]) -> bool {
    let sum: u32 = digits[1..]
        .iter()
        .rev()
        .zip([1, 2].into_iter().cycle())
        .map(|(d, weight)| d * weight)
        .sum();
    9 - sum % 9 == digits[0]
}

/// The Luhn check of payment cards.
fn is_card(digits: &[u32]) -> bool {
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 0 {
                d
            } else {
                d * 2 / 10 + d * 2 % 10
            }
        })
        .sum();
    sum.is_multiple_of(10) && (3..=6).contains(&digits[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_of_each_kind_are_cut_out_of_their_sentence() {
        use Kind::*;
        for (text, expected) in [
            (
                "本契約は令和八年四月一日に締結した。",
                vec![(Date, "令和八年四月一日")],
            ),
            (
                "二〇二六年十二月二十日付の覚書による。",
                vec![(Date, "二〇二六年十二月二十日")],
            ),
            ("発行日:R8.4.1", vec![(Date, "R8.4.1")]),
            ("生年月日 S55/12/3", vec![(Date, "S55/12/3")]),
            (
                "納期は２０２６年４月１日とする。",
                vec![(Date, "2026年4月1日")],
            ),
            ("2026年13月45日という表記", vec![]),
            (
                "請負代金は金壱百弐拾万円とする。",
                vec![(Amount, "壱百弐拾万円")],
            ),
            ("合計 ￥1,200,000-", vec![(Amount, "¥1,200,000")]),
            ("報酬は1億2,000万円とする。", vec![(Amount, "1億2,000万円")]),
            (
                "売上は3.5億円、補助額は500千円",
                vec![(Amount, "3.5億円"), (Amount, "500千円")],
            ),
            ("対価は10,000米ドルとする。", vec![(Amount, "10,000米ドル")]),
            ("電話 03(1234)5678 まで", vec![(Phone, "03(1234)5678")]),
            (
                "電話番号：０３－１２３４－５６７８",
                vec![(Phone, "03-1234-5678")],
            ),
            ("TEL +81-3-1234-5678", vec![(Phone, "+81-3-1234-5678")]),
            ("携帯は09012345678です。", vec![(Phone, "09012345678")]),
            ("注文番号 2026-0401-1234 を記載する。", vec![]),
            (
                "本店は大阪市北区梅田二丁目4番9号に置く。",
                vec![(Address, "大阪市北区梅田二丁目4番9号")],
            ),
            (
                "〒100-0005 東京都千代田区丸の内1-2-3 青葉ビル5階",
                vec![
                    (PostalCode, "100-0005"),
                    (Address, "東京都千代田区丸の内1-2-3 青葉ビル5階"),
                ],
            ),
            (
                "長野県北佐久郡軽井沢町大字長倉1234番地",
                vec![(Address, "長野県北佐久郡軽井沢町大字長倉1234番地")],
            ),
            ("氏名：山田 花子", vec![(Person, "山田 花子")]),
            ("氏名\n山田花子\n年齢", vec![(Person, "山田花子")]),
            ("佐藤太郎様", vec![(Person, "佐藤太郎")]),
            ("代表取締役　高橋 健一", vec![(Person, "高橋 健一")]),
            ("フリガナ：ﾔﾏﾀﾞ ﾊﾅｺ", vec![(Person, "ヤマダ ハナコ")]),
            ("立会人として田中 誠が出席した。", vec![(Person, "田中 誠")]),
            ("各位様、お客様、製品仕様、様式1の氏名", vec![]),
            (
                "株式会社青葉（以下「甲」という。）は",
                vec![(Company, "株式会社青葉")],
            ),
            (
                "受託者は見本商事株式会社とする。",
                vec![(Company, "見本商事株式会社")],
            ),
            ("㈱山川製作所 御中", vec![(Company, "(株)山川製作所")]),
            (
                "売主株式会社さくらは製品を納入する。",
                vec![(Company, "株式会社さくら")],
            ),
            (
                "ABC Trading Co., Ltd.と契約した。",
                vec![(Company, "ABC Trading Co., Ltd.")],
            ),
            ("株式会社の設立に関する規定を定める。", vec![]),
            (
                "個人番号 1234 5678 9018",
                vec![(MyNumber, "1234 5678 9018")],
            ),
            (
                "登録番号 T7000012050002",
                vec![(CorporateNumber, "T7000012050002")],
            ),
            ("4111-1111-1111-1111", vec![(Card, "4111-1111-1111-1111")]),
            ("普通預金 1234567", vec![(BankAccount, "1234567")]),
            (
                "連絡先:a.b@example.co.jpまで",
                vec![(Email, "a.b@example.co.jp")],
            ),
        ] {
            let expected: Vec<_> = expected.iter().map(|&(k, t)| (k, t.to_owned())).collect();
            assert_eq!(kinds_in(text), expected, "{text}");
        }
    }

    #[test]
    fn width_case_and_spaces_do_not_matter() {
        assert_eq!(fold("Ａｏｂａ　ｶﾞｽ"), fold("aoba ガス"));
        assert_eq!(fold("⼭田"), "山田");
    }
}
