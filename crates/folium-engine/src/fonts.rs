//! Take what removed text leaves in the fonts it was set in.
//!
//! An embedded font holds only the characters its document uses. One that no remaining text uses
//! any more was in the removed words, and its shape, width and code tell which it is.
use anyhow::{Context, Result, ensure};
use reader_ops::{
    edit::content::{self, Operation},
    pdf::{
        doc::EditDoc,
        obj::{Data, Dict, Obj, Ref, StreamObj},
        write::deflate,
    },
};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

type Codes = BTreeSet<u32>;

/// Everything that can be reached from the objects.
pub fn reach(doc: &EditDoc, mut next: Vec<Ref>) -> Vec<(Ref, Obj)> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    while let Some(at) = next.pop() {
        if seen.insert(at)
            && let Some(object) = doc.get(at)
        {
            object.refs(&mut next);
            out.push((at, object));
        }
    }
    out
}

pub fn dict_of(object: &Obj) -> Option<&Dict> {
    match object {
        Obj::Dict(dict) => Some(dict),
        Obj::Stream(stream) => Some(&stream.dict),
        _ => None,
    }
}

/// The decoded content of a page.
pub fn page_content(doc: &EditDoc, page: Ref) -> Vec<u8> {
    let contents = doc.get_dict(page).and_then(|d| doc.dget(&d, b"Contents"));
    let parts = match contents {
        Some(Obj::Array(parts)) => parts,
        Some(part) => vec![part],
        None => Vec::new(),
    };
    let mut out = Vec::new();
    for part in parts {
        if let Obj::Stream(stream) = doc.resolve(&part) {
            out.extend(doc.stream_decoded(&stream).unwrap_or_default());
            out.push(b'\n');
        }
    }
    out
}

/// The codes the document's text uses in each of its fonts.
pub struct Used(HashMap<Ref, Codes>);

impl Used {
    pub fn read(doc: &EditDoc) -> Result<Self> {
        let mut used = Self(HashMap::new());
        for page in doc.pages() {
            let resources = doc.inherited(page, b"Resources").map(|r| doc.resolve(&r));
            let resources = resources.as_ref().and_then(dict_of);
            used.scan(doc, &page_content(doc, page), resources)?;
        }
        for (_, object) in reach(doc, doc.root().into_iter().collect()) {
            match &object {
                Obj::Stream(stream)
                    if stream.dict.name(b"Subtype") == Some(b"Form")
                        || stream.dict.has(b"PatternType") =>
                {
                    let resources = doc.dget(&stream.dict, b"Resources");
                    let resources = resources.as_ref().and_then(dict_of);
                    let content = doc.stream_decoded(stream).unwrap_or_default();
                    used.scan(doc, &content, resources)?;
                }
                _ => {}
            }
        }
        Ok(used)
    }

    fn scan(&mut self, doc: &EditDoc, content: &[u8], resources: Option<&Dict>) -> Result<()> {
        let fonts = resources.and_then(|r| doc.dget(r, b"Font"));
        let fonts = fonts.as_ref().and_then(dict_of);
        let mut font: Option<(Ref, bool)> = None;
        let mut saved = Vec::new();
        for Operation {
            operator, operands, ..
        } in content::parse(content)
        {
            match operator.as_str() {
                "q" => saved.push(font),
                "Q" => font = saved.pop().unwrap_or(font),
                "Tf" => {
                    let named = match operands.first() {
                        Some(Obj::Name(name)) => fonts.and_then(|f| f.get(name)),
                        _ => None,
                    };
                    font = match named {
                        Some(&Obj::Ref(at)) => {
                            let wide = doc
                                .get_dict(at)
                                .is_some_and(|d| d.name(b"Subtype") == Some(b"Type0"));
                            Some((at, wide))
                        }
                        _ => None,
                    };
                }
                "Tj" | "TJ" | "'" | "\"" => {
                    let mut strings = Vec::new();
                    for operand in &operands {
                        match operand {
                            Obj::Str(text) => strings.push(text),
                            Obj::Array(items) => {
                                strings.extend(items.iter().filter_map(|item| match item {
                                    Obj::Str(text) => Some(text),
                                    _ => None,
                                }));
                            }
                            _ => {}
                        }
                    }
                    if strings.iter().all(|s| s.is_empty()) {
                        continue;
                    }
                    let (at, wide) = font.context("文字のフォントを特定できません")?;
                    let codes = self.0.entry(at).or_default();
                    for text in strings {
                        for code in text.chunks(if wide { 2 } else { 1 }) {
                            codes.insert(code.iter().fold(0, |n, &b| n << 8 | u32::from(b)));
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// A font program and the glyphs in it that text used to use, and that text still uses.
#[derive(Default)]
struct Program {
    lost: BTreeSet<u16>,
    kept: BTreeSet<u16>,
}

/// Remove the codes that were used before and are not any more. Fails when a character other
/// than a plain letter could be told from what stays.
pub fn forget(doc: &mut EditDoc, before: &Used, after: &Used) -> Result<()> {
    let none = Codes::new();
    let lost: BTreeMap<Ref, (Codes, &Codes)> = before
        .0
        .iter()
        .map(|(&at, codes)| {
            let kept = after.0.get(&at).unwrap_or(&none);
            let lost: Codes = codes.difference(kept).copied().collect();
            (at, (lost, kept))
        })
        .collect();
    if lost.values().all(|(lost, _)| lost.is_empty()) {
        return Ok(());
    }

    // Fonts can share their parts: a horizontal and a vertical one, for example.
    let mut maps: BTreeMap<Ref, (Codes, Codes)> = BTreeMap::new();
    let mut descendants: BTreeMap<Ref, (Codes, Codes)> = BTreeMap::new();
    let mut programs: BTreeMap<Ref, Program> = BTreeMap::new();
    let mut lettered: BTreeMap<Ref, [BTreeSet<Vec<u8>>; 2]> = BTreeMap::new();
    for (&at, (lost, kept)) in &lost {
        let Some(font) = doc.get_dict(at) else {
            continue;
        };
        let map = to_unicode(doc, &font);
        // The remaining text of a font whose characters are all plain letters does not tell more
        // than which letters of the alphabet the removed words had.
        let telling = lost.iter().any(|code| match &map {
            Some((_, map)) => map
                .get(code)
                .is_none_or(|text| text.iter().any(|&unit| unit > 0x24f)),
            None => font.name(b"Subtype") == Some(b"Type0"),
        });
        if let Some((at, _)) = map {
            let codes = maps.entry(at).or_default();
            codes.0.extend(lost);
            codes.1.extend(*kept);
        }
        let failed = "消した文字の形がフォントに残ります";
        if font.name(b"Subtype") == Some(b"Type0") {
            let Some((under, dict)) = descendant(doc, &font) else {
                ensure!(!telling, failed);
                continue;
            };
            let Some((program, _)) = embedded(doc, &dict) else {
                continue;
            };
            if !matches!(font.name(b"Encoding"), Some(b"Identity-H" | b"Identity-V")) {
                ensure!(!telling, failed);
                continue;
            }
            let codes = descendants.entry(under).or_default();
            codes.0.extend(lost);
            codes.1.extend(*kept);
            let glyphs = glyphs_of_cids(doc, &dict, program)?;
            let entry = programs.entry(program).or_default();
            entry.lost.extend(lost.iter().filter_map(|&c| glyphs(c)));
            entry.kept.extend(kept.iter().filter_map(|&c| glyphs(c)));
        } else {
            if let Some((program, key)) = embedded(doc, &font) {
                let bytes = decoded(doc, program).context("フォントを読み取れません")?;
                let found = if key == b"FontFile2" {
                    let glyphs = |codes: &Codes| glyphs_of_codes(&bytes, codes);
                    let entry = programs.entry(program).or_default();
                    entry.kept.extend(glyphs(kept));
                    let found = glyphs(lost);
                    entry.lost.extend(&found);
                    !found.is_empty()
                } else if key == b"FontFile" {
                    let names = names_of_codes(doc, &font, &bytes);
                    let of = |codes: &Codes| -> Vec<Vec<u8>> {
                        codes.iter().filter_map(|c| names.get(c).cloned()).collect()
                    };
                    let entry = lettered.entry(program).or_default();
                    entry[1].extend(of(kept));
                    let found = of(lost);
                    entry[0].extend(found.iter().cloned());
                    !found.is_empty()
                } else {
                    false
                };
                ensure!(!telling || found, failed);
            }
            if !lost.is_empty() {
                let font = without_codes(doc, font, lost);
                doc.set(at, Obj::Dict(font));
            }
        }
    }

    for (at, (lost, kept)) in maps {
        let lost: Codes = lost.difference(&kept).copied().collect();
        if !lost.is_empty()
            && let Some(Obj::Stream(stream)) = doc.get(at)
            && let Some(map) = read_map(doc, &stream)
        {
            let map = map.into_iter().filter(|(code, _)| !lost.contains(code));
            let wide = code_length(doc, &stream);
            replace(doc, at, write_map(map, wide).into_bytes());
        }
    }
    for (at, (lost, kept)) in descendants {
        let lost: Codes = lost.difference(&kept).copied().collect();
        let Some(mut dict) = doc.get_dict(at).filter(|_| !lost.is_empty()) else {
            continue;
        };
        if let Some(Obj::Array(widths)) = doc.dget(&dict, b"W") {
            dict.set("W", Obj::Array(without_widths(doc, &widths, &lost)?));
        }
        if let Some(&Obj::Ref(map)) = dict.get(b"CIDToGIDMap")
            && let Some(mut bytes) = decoded(doc, map)
        {
            for code in &lost {
                if let Some(pair) = bytes.get_mut(*code as usize * 2..*code as usize * 2 + 2) {
                    pair.fill(0);
                }
            }
            replace(doc, map, bytes);
        }
        if let Some(&Obj::Ref(descriptor)) = dict.get(b"FontDescriptor")
            && let Some(mut descriptor_dict) = doc.get_dict(descriptor)
        {
            // An optional list of the characters the font has.
            descriptor_dict.remove(b"CIDSet");
            doc.set(descriptor, Obj::Dict(descriptor_dict));
        }
        doc.set(at, Obj::Dict(dict));
    }
    for (at, Program { lost, kept }) in programs {
        let lost: BTreeSet<u16> = lost
            .difference(&kept)
            .copied()
            .filter(|&g| g != 0)
            .collect();
        if lost.is_empty() {
            continue;
        }
        let mut bytes = decoded(doc, at).context("フォントを読み取れません")?;
        blank_program(&mut bytes, &lost, &kept).context("フォントを整理できません")?;
        replace(doc, at, bytes);
    }
    for (at, [lost, kept]) in lettered {
        let lost: BTreeSet<&[u8]> = lost
            .difference(&kept)
            .map(Vec::as_slice)
            .filter(|name| *name != b".notdef")
            .collect();
        if lost.is_empty() {
            continue;
        }
        let bytes = decoded(doc, at).context("フォントを読み取れません")?;
        let (bytes, lengths) =
            without_letters(&bytes, &lost).context("フォントを整理できません")?;
        replace(doc, at, bytes);
        if let Some(Obj::Stream(mut stream)) = doc.get(at) {
            for (key, length) in ["Length1", "Length2", "Length3"].into_iter().zip(lengths) {
                stream.dict.set(key, length);
            }
            doc.set(at, Obj::Stream(stream));
        }
    }
    Ok(())
}

pub fn decoded(doc: &EditDoc, at: Ref) -> Option<Vec<u8>> {
    match doc.get(at)? {
        Obj::Stream(stream) => doc.stream_decoded(&stream),
        _ => None,
    }
}

pub fn replace(doc: &mut EditDoc, at: Ref, bytes: Vec<u8>) {
    let Some(Obj::Stream(stream)) = doc.get(at) else {
        return;
    };
    let mut dict = stream.dict;
    for key in [b"DecodeParms".as_slice(), b"DL", b"UseCMap"] {
        dict.remove(key);
    }
    if dict.has(b"Length1") {
        dict.set("Length1", bytes.len());
    }
    dict.set("Filter", Obj::Name(b"FlateDecode".to_vec()));
    let data = Data::Bytes(deflate(&bytes, 6).into());
    doc.set(at, Obj::Stream(Box::new(StreamObj { dict, data })));
}

fn descendant(doc: &EditDoc, font: &Dict) -> Option<(Ref, Dict)> {
    match doc.dget(font, b"DescendantFonts")? {
        Obj::Array(items) => match items.first()? {
            &Obj::Ref(at) => Some((at, doc.get_dict(at)?)),
            _ => None,
        },
        _ => None,
    }
}

/// The font program, and the key that tells its format.
fn embedded(doc: &EditDoc, font: &Dict) -> Option<(Ref, &'static [u8])> {
    let descriptor = doc.dget(font, b"FontDescriptor")?;
    let descriptor = dict_of(&descriptor)?;
    let keys: [&[u8]; 3] = [b"FontFile", b"FontFile2", b"FontFile3"];
    keys.into_iter().find_map(|key| match descriptor.get(key) {
        Some(&Obj::Ref(at)) => Some((at, key)),
        _ => None,
    })
}

/// A simple font's own tables without the codes.
fn without_codes(doc: &EditDoc, mut font: Dict, lost: &Codes) -> Dict {
    let first = doc.dget(&font, b"FirstChar").and_then(|v| v.as_f64());
    let first = first.unwrap_or(0.) as u32;
    if let Some(Obj::Array(mut widths)) = doc.dget(&font, b"Widths") {
        for code in lost {
            if let Some(width) = code
                .checked_sub(first)
                .and_then(|i| widths.get_mut(i as usize))
            {
                *width = Obj::Int(0);
            }
        }
        font.set("Widths", Obj::Array(widths));
    }
    let mut dropped = Vec::new();
    if let Some(Obj::Dict(mut encoding)) = doc.dget(&font, b"Encoding")
        && let Some(Obj::Array(mut names)) = doc.dget(&encoding, b"Differences")
    {
        let mut code = 0;
        for item in &mut names {
            if let Some(start) = item.as_f64() {
                code = start as u32;
            } else if let Obj::Name(name) = item {
                if lost.contains(&code) {
                    dropped.push(std::mem::replace(name, b".notdef".to_vec()));
                }
                code += 1;
            }
        }
        let left = |name: &Vec<u8>| !names.iter().any(|n| matches!(n, Obj::Name(n) if n == name));
        dropped.retain(left);
        encoding.set("Differences", Obj::Array(names));
        font.set("Encoding", Obj::Dict(encoding));
    }
    if let Some(Obj::Dict(mut drawings)) = doc.dget(&font, b"CharProcs") {
        drawings.0.retain(|(name, _)| !dropped.contains(name));
        font.set("CharProcs", Obj::Dict(drawings));
    }
    if let Some(Obj::Dict(mut descriptor)) = doc.dget(&font, b"FontDescriptor") {
        // An optional list of the glyphs the font has.
        if descriptor.remove(b"CharSet").is_some() {
            font.set("FontDescriptor", Obj::Dict(descriptor));
        }
    }
    font
}

/// The widths of a composite font without the codes.
fn without_widths(doc: &EditDoc, widths: &[Obj], lost: &Codes) -> Result<Vec<Obj>> {
    let number = |at: usize| widths.get(at).and_then(|v| doc.resolve(v).as_f64());
    let mut out = Vec::new();
    let mut at = 0;
    while at < widths.len() {
        let first = number(at).context("文字幅を読み取れません")? as u32;
        if let Some(Obj::Array(list)) = widths.get(at + 1).map(|v| doc.resolve(v)) {
            for (code, width) in (first..).zip(list) {
                if !lost.contains(&code) {
                    out.extend([Obj::Int(code.into()), Obj::Array(vec![width])]);
                }
            }
            at += 2;
        } else {
            let last = number(at + 1).context("文字幅を読み取れません")? as u32;
            let width = widths.get(at + 2).context("文字幅を読み取れません")?;
            let mut from = first;
            let stops = lost.range(first..=last.max(first)).copied();
            for stop in stops.chain([last + 1]) {
                if stop > from {
                    out.extend([from, stop - 1].map(|c| Obj::Int(c.into())));
                    out.push(width.clone());
                }
                from = stop + 1;
            }
            at += 3;
        }
    }
    Ok(out)
}

/// The font's code map as UTF-16 units.
type Map = BTreeMap<u32, Vec<u16>>;

fn to_unicode(doc: &EditDoc, font: &Dict) -> Option<(Ref, Map)> {
    let &Obj::Ref(at) = font.get(b"ToUnicode")? else {
        return None;
    };
    match doc.get(at)? {
        Obj::Stream(stream) => Some((at, read_map(doc, &stream)?)),
        _ => None,
    }
}

fn number(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |n, &b| n << 8 | u32::from(b))
}

fn units(bytes: &[u8]) -> Vec<u16> {
    bytes.chunks(2).map(|pair| number(pair) as u16).collect()
}

fn read_map(doc: &EditDoc, stream: &StreamObj) -> Option<Map> {
    let mut map = Map::new();
    for operation in content::parse(&doc.stream_decoded(stream)?) {
        let items = &operation.operands;
        match operation.operator.as_str() {
            "endbfchar" => {
                for pair in items.as_chunks::<2>().0 {
                    if let [Obj::Str(code), Obj::Str(text)] = pair {
                        map.insert(number(code), units(text));
                    }
                }
            }
            "endbfrange" => {
                for range in items.as_chunks::<3>().0 {
                    let [Obj::Str(from), Obj::Str(to), target] = range else {
                        continue;
                    };
                    let codes = number(from)..=number(to).min(number(from).saturating_add(0xffff));
                    for (i, code) in codes.enumerate() {
                        let text = match target {
                            Obj::Str(text) => {
                                let mut text = units(text);
                                let last = text.last_mut()?;
                                *last = last.wrapping_add(i as u16);
                                text
                            }
                            Obj::Array(list) => match list.get(i) {
                                Some(Obj::Str(text)) => units(text),
                                _ => continue,
                            },
                            _ => continue,
                        };
                        map.insert(code, text);
                    }
                }
            }
            _ => {}
        }
    }
    (!map.is_empty()).then_some(map)
}

/// The number of bytes in the map's codes.
fn code_length(doc: &EditDoc, stream: &StreamObj) -> usize {
    let content = doc.stream_decoded(stream).unwrap_or_default();
    let operations = content::parse(&content);
    let space = operations
        .iter()
        .find(|o| o.operator == "endcodespacerange");
    match space.and_then(|o| o.operands.first()) {
        Some(Obj::Str(code)) => code.len().clamp(1, 4),
        _ => 2,
    }
}

fn write_map(map: impl Iterator<Item = (u32, Vec<u16>)>, length: usize) -> String {
    let digits = length * 2;
    let mut out = format!(
        "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n1 begincodespacerange\n\
         <{:0digits$x}> <{}>\nendcodespacerange\n",
        0,
        "ff".repeat(length)
    );
    let entries: Vec<_> = map.collect();
    for part in entries.chunks(100) {
        out += &format!("{} beginbfchar\n", part.len());
        for (code, text) in part {
            let text: String = text.iter().map(|unit| format!("{unit:04x}")).collect();
            out += &format!("<{code:0digits$x}> <{text}>\n");
        }
        out += "endbfchar\n";
    }
    out + "endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n"
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(number(bytes.get(at..at + 2)?) as u16)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<usize> {
    Some(number(bytes.get(at..at + 4)?) as usize)
}

/// Where a table is in an OpenType font.
fn table(font: &[u8], tag: &[u8; 4]) -> Option<std::ops::Range<usize>> {
    let count = usize::from(u16_at(font, 4)?);
    let record = (0..count)
        .map(|i| 12 + i * 16)
        .find(|&at| font.get(at..at + 4) == Some(tag))?;
    let start = u32_at(font, record + 8)?;
    let end = start.checked_add(u32_at(font, record + 12)?)?;
    (end <= font.len()).then_some(start..end)
}

/// One table that takes a code to a glyph.
struct CodeMap<'a>(&'a [u8]);

impl CodeMap<'_> {
    fn glyph(&self, code: u32) -> Option<u16> {
        let map = self.0;
        let short = u16::try_from(code).ok()?;
        let glyph = match u16_at(map, 0)? {
            0 => u16::from(*map.get(6 + code as usize).filter(|_| code < 256)?),
            4 => {
                let twice = usize::from(u16_at(map, 6)?);
                let at = (0..twice)
                    .step_by(2)
                    .find(|&i| u16_at(map, 14 + i).is_some_and(|end| end >= short))?;
                let start = u16_at(map, 16 + twice + at)?;
                let delta = u16_at(map, 16 + twice * 2 + at)?;
                let offset_at = 16 + twice * 3 + at;
                let offset = usize::from(u16_at(map, offset_at)?);
                if short < start {
                    return None;
                }
                if offset == 0 {
                    short.wrapping_add(delta)
                } else {
                    let glyph = u16_at(map, offset_at + offset + usize::from(short - start) * 2)?;
                    glyph.wrapping_add(if glyph == 0 { 0 } else { delta })
                }
            }
            6 => {
                let index = short.checked_sub(u16_at(map, 6)?)?;
                (index < u16_at(map, 8)?).then_some(())?;
                u16_at(map, 10 + usize::from(index) * 2)?
            }
            _ => return None,
        };
        (glyph != 0).then_some(glyph)
    }
}

fn code_maps(font: &[u8]) -> Vec<CodeMap<'_>> {
    let Some(place) = table(font, b"cmap") else {
        return Vec::new();
    };
    let bytes = &font[place];
    let count = usize::from(u16_at(bytes, 2).unwrap_or(0));
    (0..count)
        .filter_map(|i| Some(CodeMap(bytes.get(u32_at(bytes, 4 + i * 8 + 4)?..)?)))
        .collect()
}

fn glyphs_of_codes(font: &[u8], codes: &Codes) -> BTreeSet<u16> {
    let maps = code_maps(font);
    let both = codes.iter().flat_map(|&code| [code, 0xf000 + code]);
    both.flat_map(|code| maps.iter().filter_map(move |map| map.glyph(code)))
        .collect()
}

fn position(bytes: &[u8], part: &[u8]) -> Option<usize> {
    bytes.windows(part.len()).position(|w| w == part)
}

/// The names a Type 1 font's codes have, from the PDF or from the program itself.
fn names_of_codes(doc: &EditDoc, font: &Dict, program: &[u8]) -> HashMap<u32, Vec<u8>> {
    let mut names = HashMap::new();
    let clear = &program[..position(program, b"eexec").unwrap_or(program.len())];
    // `dup 65 /A put`
    let words: Vec<&[u8]> = clear
        .split(u8::is_ascii_whitespace)
        .filter(|w| !w.is_empty())
        .collect();
    for part in words.windows(4) {
        if let [b"dup", code, [b'/', name @ ..], b"put"] = part
            && let Some(code) = std::str::from_utf8(code).ok().and_then(|c| c.parse().ok())
        {
            names.insert(code, name.to_vec());
        }
    }
    let encoding = doc.dget(font, b"Encoding");
    let encoding = encoding.as_ref().and_then(dict_of);
    if let Some(Obj::Array(list)) = encoding.and_then(|e| doc.dget(e, b"Differences")) {
        let mut code = 0;
        for item in list {
            if let Obj::Name(name) = item {
                names.insert(code, name);
                code += 1;
            } else if let Some(start) = item.as_f64() {
                code = start as u32;
            }
        }
    }
    names
}

/// The encryption of Type 1 fonts, whose key is a part of the format.
fn cipher(bytes: &[u8], decrypt: bool) -> Vec<u8> {
    let mut key: u16 = 55665;
    let mut step = |&byte: &u8| {
        let out = byte ^ (key >> 8) as u8;
        let secret = if decrypt { byte } else { out };
        key = u16::from(secret)
            .wrapping_add(key)
            .wrapping_mul(52845)
            .wrapping_add(22719);
        out
    };
    bytes.iter().map(&mut step).collect()
}

/// A Type 1 program without the letters, and the lengths of its three parts.
fn without_letters(program: &[u8], lost: &BTreeSet<&[u8]>) -> Option<(Vec<u8>, [usize; 3])> {
    let mut start = position(program, b"eexec")? + 5;
    while program.get(start)?.is_ascii_whitespace() {
        start += 1;
    }
    let (clear, rest) = program.split_at(start);
    // The part ends with 512 zeros and a word. One written as digits is not handled.
    let end = rest
        .windows(64)
        .position(|w| w.iter().all(|b| matches!(b, b'0' | b'\n' | b'\r')))
        .unwrap_or(rest.len());
    let (secret, tail) = rest.split_at(end);
    if secret.get(..4)?.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let plain = cipher(secret, true);
    // `/CharStrings count dict dup begin`
    let list = position(&plain, b"/CharStrings ")? + 13;
    let mut at = list + plain[list..].iter().position(|b| *b == b' ')?;
    let count: usize = std::str::from_utf8(&plain[list..at]).ok()?.parse().ok()?;
    let mut out = Vec::new();
    let mut found = 0;
    // `/name length RD bytes ND`
    while let Some(next) = plain[at..].iter().position(|&b| b == b'/') {
        let from = at + next;
        out.extend_from_slice(&plain[at..from]);
        let head = &plain[from..plain.len().min(from + 200)];
        let mut words = head.splitn(4, |b| *b == b' ');
        let name = &words.next()?[1..];
        let length = words
            .next()
            .and_then(|w| std::str::from_utf8(w).ok()?.parse::<usize>().ok());
        let (Some(length), Some(token)) = (length, words.next()) else {
            // The names after the letters.
            at = from;
            break;
        };
        let digits = length.to_string().len();
        let body = from + 1 + name.len() + 1 + digits + 1 + token.len() + 1;
        let mut end = body + length;
        end += plain
            .get(end..)?
            .iter()
            .position(|b| matches!(b, b'\n' | b'\r'))?
            + 1;
        if lost.contains(name) {
            found += 1;
        } else {
            out.extend_from_slice(&plain[from..end]);
        }
        at = end;
    }
    out.extend_from_slice(&plain[at..]);
    if found == 0 {
        return None;
    }
    let count = count.checked_sub(found)?.to_string();
    let out = [&plain[..list], count.as_bytes(), &out].concat();

    let mut head = Vec::with_capacity(clear.len());
    for line in clear.split_inclusive(|&b| matches!(b, b'\n' | b'\r')) {
        let mut words = line
            .split(u8::is_ascii_whitespace)
            .filter(|w| !w.is_empty());
        let gone = words.next() == Some(b"dup".as_slice())
            && words
                .nth(1)
                .is_some_and(|w| w.first() == Some(&b'/') && lost.contains(&w[1..]));
        if !gone {
            head.extend_from_slice(line);
        }
    }
    let secret = cipher(&out, false);
    let lengths = [head.len(), secret.len(), tail.len()];
    Some(([head.as_slice(), &secret, tail].concat(), lengths))
}

/// How a composite font's characters lead to the glyphs of its program.
fn glyphs_of_cids(
    doc: &EditDoc,
    font: &Dict,
    program: Ref,
) -> Result<Box<dyn Fn(u32) -> Option<u16>>> {
    if let Some(Obj::Stream(map)) = doc.dget(font, b"CIDToGIDMap") {
        let map = doc.stream_decoded(&map).unwrap_or_default();
        return Ok(Box::new(move |cid| u16_at(&map, cid as usize * 2)));
    }
    let bytes = decoded(doc, program).context("フォントを読み取れません")?;
    let compact = if bytes.first() == Some(&1) && bytes.get(..4) != Some(&[0, 1, 0, 0]) {
        Some(bytes.as_slice())
    } else {
        table(&bytes, b"CFF ").map(|place| &bytes[place])
    };
    if let Some(compact) = compact {
        let font = Compact::read(compact).context("フォントを読み取れません")?;
        if font.keyed {
            let cids: HashMap<u32, u16> = (1..)
                .zip(font.charset(compact).context("フォントを読み取れません")?)
                .map(|(glyph, cid)| (u32::from(cid), glyph))
                .collect();
            return Ok(Box::new(move |cid| cids.get(&cid).copied()));
        }
    }
    Ok(Box::new(|cid| u16::try_from(cid).ok()))
}

/// Empty the glyphs as if the font had never held them.
fn blank_program(font: &mut Vec<u8>, lost: &BTreeSet<u16>, kept: &BTreeSet<u16>) -> Option<()> {
    if table(font, b"glyf").is_some() {
        return blank_outlines(font, lost, kept);
    }
    if let Some(place) = table(font, b"CFF ") {
        let mut compact = font[place.clone()].to_vec();
        blank_compact(&mut compact, lost)?;
        // A longer table would run into the next one.
        if compact.len() != place.len() {
            return None;
        }
        font[place].copy_from_slice(&compact);
        return blank_metrics(font, lost);
    }
    blank_compact(font, lost)
}

fn blank_outlines(font: &mut [u8], lost: &BTreeSet<u16>, kept: &BTreeSet<u16>) -> Option<()> {
    let (glyf, loca) = (table(font, b"glyf")?, table(font, b"loca")?);
    let long = u16_at(font, table(font, b"head")?.start + 50)? != 0;
    let width = if long { 4 } else { 2 };
    let count = loca.len() / width;
    let offset = |i: usize| {
        let at = loca.start + i * width;
        if long {
            u32_at(font, at)
        } else {
            Some(usize::from(u16_at(font, at)?) * 2)
        }
    };
    let offsets: Vec<usize> = (0..count).map(offset).collect::<Option<_>>()?;
    let outlines = font[glyf.clone()].to_vec();
    let outline = |glyph: u16| {
        let at = usize::from(glyph);
        outlines.get(*offsets.get(at)?..*offsets.get(at + 1)?)
    };
    // A letter with an accent is made of the glyphs of others.
    let mut parts = BTreeSet::new();
    let mut next: Vec<u16> = kept.iter().copied().chain([0]).collect();
    while let Some(glyph) = next.pop() {
        let Some(data) = outline(glyph).filter(|_| parts.insert(glyph)) else {
            continue;
        };
        if u16_at(data, 0).is_none_or(|contours| contours < 0x8000) {
            continue;
        }
        let mut at = 10;
        while let (Some(flags), Some(part)) = (u16_at(data, at), u16_at(data, at + 2)) {
            next.push(part);
            at += if flags & 1 != 0 { 8 } else { 6 };
            at += match flags {
                f if f & 0x8 != 0 => 2,
                f if f & 0x40 != 0 => 4,
                f if f & 0x80 != 0 => 8,
                _ => 0,
            };
            if flags & 0x20 == 0 {
                break;
            }
        }
    }
    let gone: BTreeSet<u16> = lost.difference(&parts).copied().collect();
    let mut packed = Vec::with_capacity(outlines.len());
    let mut starts = Vec::with_capacity(count);
    for i in 0..count {
        starts.push(packed.len());
        let glyph = u16::try_from(i).ok()?;
        if i + 1 < count && !gone.contains(&glyph) {
            packed.extend_from_slice(outline(glyph)?);
            packed.resize(packed.len().next_multiple_of(2), 0);
        }
    }
    if packed.len() > outlines.len() {
        return None;
    }
    font[glyf.clone()].fill(0);
    font[glyf.start..][..packed.len()].copy_from_slice(&packed);
    for (i, start) in starts.into_iter().enumerate() {
        let at = loca.start + i * width;
        if long {
            font[at..at + 4].copy_from_slice(&u32::try_from(start).ok()?.to_be_bytes());
        } else {
            font[at..at + 2].copy_from_slice(&u16::try_from(start / 2).ok()?.to_be_bytes());
        }
    }
    blank_metrics(font, &gone)
}

fn blank_metrics(font: &mut [u8], lost: &BTreeSet<u16>) -> Option<()> {
    let (Some(head), Some(metrics)) = (table(font, b"hhea"), table(font, b"hmtx")) else {
        return Some(());
    };
    let full = usize::from(u16_at(font, head.start + 34)?);
    for &glyph in lost {
        let glyph = usize::from(glyph);
        let (at, length) = if glyph < full {
            (glyph * 4, 4)
        } else {
            (full * 4 + (glyph - full) * 2, 2)
        };
        if let Some(place) = font[metrics.clone()].get_mut(at..at + length) {
            place.fill(0);
        }
    }
    Some(())
}

/// The parts of a Compact Font Format program that name and draw its glyphs.
struct Compact {
    /// Glyphs are known by character numbers rather than names.
    keyed: bool,
    charset: usize,
    /// Where the number of the charset's place is written, and its length.
    charset_at: Option<(usize, usize)>,
    names: Index,
    drawings: Index,
}

/// A list of byte strings.
struct Index {
    items: Vec<std::ops::Range<usize>>,
    /// Where the first offset is written, and the size of each.
    offsets: usize,
    width: usize,
    end: usize,
}

impl Index {
    fn read(bytes: &[u8], at: usize) -> Option<Self> {
        let count = usize::from(u16_at(bytes, at)?);
        if count == 0 {
            let end = at + 2;
            return Some(Self {
                items: Vec::new(),
                offsets: end,
                width: 1,
                end,
            });
        }
        let width = usize::from(*bytes.get(at + 2)?);
        let offsets = at + 3;
        // Offsets count from the byte before the data.
        let base = offsets + (count + 1) * width - 1;
        let offset = |i: usize| {
            let at = offsets + i * width;
            Some(base + number(bytes.get(at..at + width)?) as usize)
        };
        let items = (0..count).map(|i| {
            let (start, end) = (offset(i)?, offset(i + 1)?);
            (start <= end && end <= bytes.len()).then_some(start..end)
        });
        Some(Self {
            items: items.collect::<Option<_>>()?,
            offsets,
            width,
            end: offset(count)?,
        })
    }
}

impl Compact {
    fn read(bytes: &[u8]) -> Option<Self> {
        let names = Index::read(bytes, usize::from(*bytes.get(2)?))?;
        let top = Index::read(bytes, names.end)?;
        let strings = Index::read(bytes, top.end)?;
        let place = top.items.first()?.clone();
        let mut at = place.start;
        let mut operands: Vec<(i64, usize, usize)> = Vec::new();
        let (mut keyed, mut charset, mut charset_at, mut drawings) = (false, 0, None, None);
        while at < place.end {
            let start = at;
            let byte = i64::from(*bytes.get(at)?);
            at += 1;
            let mut value = |length: usize| {
                let value = number(bytes.get(at..at + length)?);
                at += length;
                Some(i64::from(value))
            };
            let value = match byte {
                28 => i64::from(value(2)? as i16),
                29 => i64::from(value(4)? as i32),
                30 => {
                    while bytes.get(at)? & 0xf != 0xf {
                        at += 1;
                    }
                    at += 1;
                    0
                }
                32..=246 => byte - 139,
                247..=250 => (byte - 247) * 256 + value(1)? + 108,
                251..=254 => -(byte - 251) * 256 - value(1)? - 108,
                operator => {
                    let escaped = operator == 12;
                    let code = if escaped { value(1)? } else { operator };
                    let operand = operands.last().copied();
                    match (escaped, code) {
                        (true, 30) => keyed = true,
                        (false, 15) => {
                            let (value, at, length) = operand?;
                            charset = usize::try_from(value).ok()?;
                            charset_at = Some((at, length));
                        }
                        (false, 17) => drawings = usize::try_from(operand?.0).ok(),
                        _ => {}
                    }
                    operands.clear();
                    continue;
                }
            };
            operands.push((value, start, at - start));
        }
        Some(Self {
            keyed,
            charset,
            charset_at,
            names: strings,
            drawings: Index::read(bytes, drawings?)?,
        })
    }

    /// The names or character numbers of the glyphs from the second on.
    fn charset(&self, bytes: &[u8]) -> Option<Vec<u16>> {
        let count = self.drawings.items.len().saturating_sub(1);
        if self.charset <= 2 {
            // One of the standard sets, whose names are in their order.
            return (!self.keyed).then(|| (1..=count as u16).collect());
        }
        let format = *bytes.get(self.charset)?;
        let mut at = self.charset + 1;
        let mut out = Vec::with_capacity(count);
        while out.len() < count {
            let first = u16_at(bytes, at)?;
            at += 2;
            let more = match format {
                0 => 0,
                1 => u16::from(*bytes.get(at)?),
                2 => u16_at(bytes, at)?,
                _ => return None,
            };
            at += usize::from(format);
            out.extend((0..=more).map(|i| first.wrapping_add(i)));
        }
        out.truncate(count);
        Some(out)
    }
}

/// Names that come with the format. Later numbers are the font's own.
const STANDARD_NAMES: u16 = 391;

fn blank_compact(bytes: &mut Vec<u8>, lost: &BTreeSet<u16>) -> Option<()> {
    let font = Compact::read(bytes)?;
    // Draw nothing, and close the gap so that the length does not tell the glyph.
    let list = &font.drawings;
    let start = list.items.first()?.start;
    let mut packed = Vec::with_capacity(list.end - start);
    let mut ends = Vec::with_capacity(list.items.len());
    for (glyph, place) in list.items.iter().enumerate() {
        if lost.contains(&u16::try_from(glyph).ok()?) {
            packed.push(14);
        } else {
            packed.extend_from_slice(&bytes[place.clone()]);
        }
        ends.push(packed.len() + 1);
    }
    if packed.len() > list.end - start {
        return None;
    }
    for (i, end) in ends.into_iter().enumerate() {
        let at = list.offsets + (i + 1) * list.width;
        let end = u32::try_from(end).ok()?.to_be_bytes();
        bytes[at..at + list.width].copy_from_slice(&end[4 - list.width..]);
    }
    bytes[start..list.end].fill(0);
    bytes[start..start + packed.len()].copy_from_slice(&packed);

    if font.charset <= 2 {
        return (!font.keyed).then_some(());
    }
    let mut names = font.charset(bytes)?;
    let old = names.clone();
    let mut free = (0..u16::MAX).rev().filter(|n| !old.contains(n));
    for &glyph in lost {
        let Some(name) = names.get_mut(usize::from(glyph).checked_sub(1)?) else {
            continue;
        };
        if font.keyed {
            *name = free.next()?;
        } else {
            let own = name.checked_sub(STANDARD_NAMES);
            if let Some(place) = own.and_then(|i| font.names.items.get(usize::from(i))) {
                bytes[place.clone()].fill(b'x');
            }
            *name = 0;
        }
    }
    let names: Vec<u8> = names.iter().flat_map(|n| n.to_be_bytes()).collect();
    if bytes[font.charset] == 0 {
        bytes[font.charset + 1..][..names.len()].copy_from_slice(&names);
    } else {
        // Ranges cannot always be rewritten in their place, so a plain list goes to the end.
        let (at, length) = font.charset_at?;
        let place = i32::try_from(bytes.len()).ok()?;
        let number = match length {
            5 => [&[29][..], &place.to_be_bytes()].concat(),
            3 => [&[28][..], &i16::try_from(place).ok()?.to_be_bytes()].concat(),
            _ => return None,
        };
        let old = font.charset..font.charset + charset_length(bytes, &font)?;
        bytes[old].fill(0);
        bytes[at..at + length].copy_from_slice(&number);
        bytes.push(0);
        bytes.extend(names);
    }
    Some(())
}

/// The number of bytes a charset of ranges takes.
fn charset_length(bytes: &[u8], font: &Compact) -> Option<usize> {
    let format = usize::from(*bytes.get(font.charset)?);
    let count = font.drawings.items.len().saturating_sub(1);
    let (mut at, mut seen) = (font.charset + 1, 0);
    while seen < count {
        let more = number(bytes.get(at + 2..at + 2 + format)?) as usize;
        seen += more + 1;
        at += 2 + format;
    }
    Some(at - font.charset)
}

#[cfg(test)]
mod type1 {
    use super::*;

    #[test]
    fn a_letter_leaves_a_type_1_program() {
        let clear = "%!FontType1\n/Encoding 256 array\ndup 1 /gA put\ndup 2 /gB put\n\
                     readonly def\ncurrentfile eexec\n";
        // A slash inside a letter's data is not a name.
        let secret = "abcd/Subrs 0 array\n/CharStrings 3 dict dup begin\n/.notdef 2 RD nn ND\n\
                      /gA 4 RD a/ x ND\n/gB 4 RD b/ y ND\nend\nend\n/FontName get\n";
        let tail = format!("{}\ncleartomark", "0".repeat(512));
        let font = [
            clear.as_bytes(),
            &cipher(secret.as_bytes(), false),
            tail.as_bytes(),
        ]
        .concat();
        let lost = BTreeSet::from([b"gA".as_slice()]);
        let (new, [one, two, three]) = without_letters(&font, &lost).unwrap();
        assert_eq!(new.len(), one + two + three);
        assert_eq!(new[..one], *clear.replace("dup 1 /gA put\n", "").as_bytes());
        let expected = secret
            .replace("/gA 4 RD a/ x ND\n", "")
            .replace("/CharStrings 3", "/CharStrings 2");
        assert_eq!(cipher(&new[one..one + two], true), expected.as_bytes());
        assert_eq!(new[one + two..], *tail.as_bytes());
        // Nothing to remove is an error, not a success.
        assert!(without_letters(&new, &lost).is_none());
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::{Pdf, raster, write};

    /// Take one character away from the fonts and keep the page's content as it was. The page then
    /// shows what the fonts still hold.
    #[test]
    fn a_forgotten_character_is_neither_drawn_nor_named() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.pdf");
        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/sample.swift");
        let made = std::process::Command::new("swift")
            .arg(script)
            .arg(&path)
            .status();
        assert!(made.unwrap().success());
        let pdf = Pdf::open(std::fs::read(path).unwrap()).unwrap();
        let mut doc = pdf.edit().unwrap();
        let before = Used::read(&doc).unwrap();
        // The font of the contract's Japanese lines.
        let composite = |at: Ref| doc.get_dict(at).is_some_and(|f| f.has(b"DescendantFonts"));
        let (&font, codes) = before
            .0
            .iter()
            .filter(|(at, _)| composite(**at))
            .max_by_key(|(_, codes)| codes.len())
            .unwrap();
        let code = *codes.iter().nth(codes.len() / 2).unwrap();
        let glyph = |doc: &EditDoc| {
            let (_, under) = descendant(doc, &doc.get_dict(font).unwrap()).unwrap();
            let (program, _) = embedded(doc, &under).unwrap();
            glyphs_of_cids(doc, &under, program).unwrap()(code)
        };
        assert!(glyph(&doc).is_some());
        let mut after = Used(before.0.clone());
        after.0.get_mut(&font).unwrap().remove(&code);
        forget(&mut doc, &before, &after).unwrap();
        assert_eq!(glyph(&doc), None);

        let copy = Pdf::open(write(&doc).unwrap()).unwrap();
        // Its place shows the box for a missing letter, which can be wider and move its line.
        let (mut changed, mut all) = (0, 0);
        for page in 0..pdf.sizes.len() {
            let size = pdf.sizes[page];
            let (old, new) = (
                pdf.render(page, 2.).unwrap(),
                copy.render(page, 2.).unwrap(),
            );
            let lines = pdf.lines(page).unwrap();
            for line in &lines {
                let others = lines.iter().filter(|other| other.bounds != line.bounds);
                let others: Vec<_> = others.map(|other| other.bounds).collect();
                changed += usize::from(!raster::alike_outside(&old, &new, &others, size));
            }
            all += lines.len();
        }
        assert!((1..all).contains(&changed), "{changed} of {all} lines");
    }
}
