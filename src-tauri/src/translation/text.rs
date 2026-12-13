use std::collections::HashMap;
use std::ops::Range;

pub const MAX_TABLE_ROWS: usize = 200;
pub const MAX_TABLE_COLS: usize = 30;
pub const MAX_TABLE_UTF16: usize = 100_000;
pub const MAX_TABLE_LOGICAL_LINES: usize = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TableFormat {
    Csv,
    Tsv,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableTranslationInput {
    pub format: TableFormat,
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TableLayout {
    pub format: TableFormat,
    pub row_count: usize,
    pub col_count: usize,
}

fn count_line_breaks(text: &str) -> usize {
    let bytes = text.as_bytes();
    let mut count = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            count += 1;
            if bytes.get(i + 1) == Some(&b'\n') {
                i += 2;
                continue;
            }
        } else if bytes[i] == b'\n' {
            count += 1;
        }
        i += 1;
    }
    count
}

pub fn validate_table_input(table: &TableTranslationInput) -> Result<TableLayout, String> {
    let row_count = table.rows.len();
    if row_count == 0 || row_count > MAX_TABLE_ROWS {
        return Err("invalid_argument".into());
    }
    let col_count = table.rows[0].len();
    if !(2..=MAX_TABLE_COLS).contains(&col_count) {
        return Err("invalid_argument".into());
    }
    if row_count == 1 && (table.format != TableFormat::Tsv || col_count < 3) {
        return Err("invalid_argument".into());
    }

    let mut total_utf16 = 0usize;
    let mut embedded_line_breaks = 0usize;
    for row in &table.rows {
        if row.len() != col_count {
            return Err("invalid_argument".into());
        }
        for cell in row {
            total_utf16 = total_utf16.saturating_add(cell.encode_utf16().count());
            if total_utf16 > MAX_TABLE_UTF16 {
                return Err("Text exceeds 100,000 UTF-16 characters.".into());
            }
            embedded_line_breaks = embedded_line_breaks.saturating_add(count_line_breaks(cell));
            if row_count.saturating_add(embedded_line_breaks) > MAX_TABLE_LOGICAL_LINES {
                return Err("Text exceeds 2,000 lines.".into());
            }
        }
    }

    Ok(TableLayout {
        format: table.format,
        row_count,
        col_count,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ProtectionMode {
    Html,
    PlainText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ChunkBudget {
    pub max_units_per_batch: usize,
    pub max_utf16_per_segment: usize,
    pub max_utf16_per_batch: usize,
    pub max_utf8_bytes_per_segment: Option<usize>,
    pub max_utf8_bytes_per_batch: Option<usize>,
    pub max_cjk_per_segment: Option<usize>,
}

impl ChunkBudget {
    #[cfg(test)]
    pub(super) const LEGACY: Self = Self {
        max_units_per_batch: 64,
        max_utf16_per_segment: 5_000,
        max_utf16_per_batch: 12_000,
        max_utf8_bytes_per_segment: None,
        max_utf8_bytes_per_batch: None,
        max_cjk_per_segment: None,
    };
}

pub(super) fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3040..=0x30FF
            | 0x31F0..=0x31FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFF66..=0xFF9F
            | 0x20000..=0x2EBEF
            | 0x30000..=0x323AF
    )
}

pub(super) fn count_cjk_chars(text: &str) -> usize {
    text.chars().filter(|&ch| is_cjk_char(ch)).count()
}

fn json_char_utf8_len(ch: char) -> usize {
    match ch {
        '"' | '\\' | '\x08' | '\x0c' | '\n' | '\r' | '\t' => 2,
        c if (c as u32) < 0x20 => 6,
        c => c.len_utf8(),
    }
}

/// Exact serialized UTF-8 byte length of a JSON string literal (`"..."`) produced by `serde_json`.
pub(super) fn json_string_utf8_bytes(text: &str) -> usize {
    2 + text.chars().map(json_char_utf8_len).sum::<usize>()
}

#[derive(Clone)]
pub(super) struct Unit<'a> {
    pub original: &'a str,
    pub prepared: String,
    pub translate: bool,
    mode: ProtectionMode,
    placeholder_prefix: String,
    protections: Vec<&'a str>,
    pub cell_index: Option<usize>,
}

#[cfg(test)]
pub(super) fn units(text: &str, auto: bool) -> Vec<Unit<'_>> {
    units_with_mode(text, auto, ProtectionMode::Html)
}

pub(super) fn units_with_mode(text: &str, auto: bool, mode: ProtectionMode) -> Vec<Unit<'_>> {
    let mut result = Vec::new();
    let mut start = 0;
    let mut fence: Option<(u8, usize)> = None;
    let mut sentence_count = 0;
    while start < text.len() {
        let previous_count = result.len();
        let mut end = start;
        while end < text.len() && !matches!(text.as_bytes()[end], b'\r' | b'\n') {
            end += 1;
        }
        let mut next = end;
        if next < text.len() {
            next += 1;
            if text.as_bytes()[end] == b'\r' && text.as_bytes().get(next) == Some(&b'\n') {
                next += 1;
            }
        }
        let line = &text[start..end];
        let marker = fence_marker(line);
        if let Some((character, width)) = fence {
            literal(&mut result, &text[start..next], mode);
            if marker.is_some_and(|(found, count, rest)| {
                found == character && count >= width && rest.trim().is_empty()
            }) {
                fence = None;
            }
        } else if let Some((character, width, _)) = marker {
            fence = Some((character, width));
            literal(&mut result, &text[start..next], mode);
        } else {
            split_line(&mut result, line, auto, mode);
            literal(&mut result, &text[end..next], mode);
        }
        sentence_count += result[previous_count..]
            .iter()
            .filter(|unit| unit.translate)
            .count();
        // Dense short sentences retain line context instead of multiplying network batches.
        if auto && sentence_count > 2_048 {
            return units_with_mode(text, false, mode);
        }
        start = next;
    }
    result
}

pub(super) fn table_units_with_mode<'a>(
    rows: &'a [Vec<String>],
    mode: ProtectionMode,
) -> Vec<Unit<'a>> {
    let Some(first) = rows.first() else {
        return Vec::new();
    };
    let col_count = first.len();
    let mut result = Vec::with_capacity(rows.len().saturating_mul(col_count));
    for (row_idx, row) in rows.iter().enumerate() {
        for (col_idx, cell) in row.iter().enumerate() {
            if cell.is_empty() {
                continue;
            }
            let cell_index = row_idx * col_count + col_idx;
            let start_unit = result.len();
            let mut start = 0usize;
            while start < cell.len() {
                let mut end = start;
                while end < cell.len() && !matches!(cell.as_bytes()[end], b'\r' | b'\n') {
                    end += 1;
                }
                let mut next = end;
                if next < cell.len() {
                    next += 1;
                    if cell.as_bytes()[end] == b'\r' && cell.as_bytes().get(next) == Some(&b'\n') {
                        next += 1;
                    }
                }
                let line = &cell[start..end];
                push_unit(&mut result, line, mode);
                literal(&mut result, &cell[end..next], mode);
                start = next;
            }
            for unit in &mut result[start_unit..] {
                unit.cell_index = Some(cell_index);
            }
        }
    }
    result
}

fn serialize_table_cell(output: &mut String, cell: &str, format: TableFormat) {
    let needs_quotes = match format {
        TableFormat::Csv => {
            cell.contains([',', '"', '\r', '\n'])
                || cell.starts_with(char::is_whitespace)
                || cell.ends_with(char::is_whitespace)
        }
        TableFormat::Tsv => cell.contains(['\t', '"', '\r', '\n']),
    };
    if !needs_quotes {
        output.push_str(cell);
        return;
    }
    output.push('"');
    for ch in cell.chars() {
        if ch == '"' {
            output.push('"');
        }
        output.push(ch);
    }
    output.push('"');
}

fn serialize_table(format: TableFormat, col_count: usize, cells: &[String]) -> String {
    if col_count == 0 || cells.is_empty() {
        return String::new();
    }
    let sep = match format {
        TableFormat::Csv => ',',
        TableFormat::Tsv => '\t',
    };
    let estimated: usize = cells.iter().map(|cell| cell.len() + 2).sum();
    let mut output = String::with_capacity(estimated);
    for (row_idx, row_cells) in cells.chunks_exact(col_count).enumerate() {
        if row_idx > 0 {
            output.push('\n');
        }
        for (col_idx, cell) in row_cells.iter().enumerate() {
            if col_idx > 0 {
                output.push(sep);
            }
            serialize_table_cell(&mut output, cell, format);
        }
    }
    output
}

pub(super) fn assemble_translated_units(
    units: &[Unit<'_>],
    translated_units: &[String],
    table: Option<TableLayout>,
) -> String {
    let Some(layout) = table else {
        return translated_units.concat();
    };
    let mut cells = vec![String::new(); layout.row_count.saturating_mul(layout.col_count)];
    for (unit, translated) in units.iter().zip(translated_units) {
        if let Some(cell_index) = unit.cell_index {
            if let Some(cell) = cells.get_mut(cell_index) {
                cell.push_str(translated);
            }
        }
    }
    serialize_table(layout.format, layout.col_count, &cells)
}

pub(super) fn unit_within_budget(unit: &Unit<'_>, budget: ChunkBudget) -> bool {
    if !unit.translate {
        return true;
    }
    if unit.prepared.encode_utf16().count() > budget.max_utf16_per_segment {
        return false;
    }
    if budget
        .max_utf8_bytes_per_segment
        .is_some_and(|max_bytes| json_string_utf8_bytes(&unit.prepared) > max_bytes)
    {
        return false;
    }
    if budget
        .max_cjk_per_segment
        .is_some_and(|max_cjk| count_cjk_chars(unit.original) > max_cjk)
    {
        return false;
    }
    true
}

#[cfg(test)]
pub(super) fn units_for_budget(
    text: &str,
    auto: bool,
    mode: ProtectionMode,
    budget: ChunkBudget,
) -> Vec<Unit<'_>> {
    let base = units_with_mode(text, auto, mode);
    units_for_budget_from_base(&base, mode, budget).into_owned()
}

pub(super) fn units_for_budget_from_base<'base, 'text>(
    base: &'base [Unit<'text>],
    mode: ProtectionMode,
    budget: ChunkBudget,
) -> std::borrow::Cow<'base, [Unit<'text>]> {
    if base.iter().all(|unit| unit_within_budget(unit, budget)) {
        return std::borrow::Cow::Borrowed(base);
    }
    let mut output = Vec::with_capacity(base.len());
    for unit in base {
        if unit_within_budget(unit, budget) {
            output.push(unit.clone());
        } else {
            let start = output.len();
            split_oversized_segment(&mut output, unit.original, mode, budget);
            for split in &mut output[start..] {
                split.cell_index = unit.cell_index;
            }
        }
    }
    std::borrow::Cow::Owned(output)
}

fn decimal_digits(mut value: usize) -> usize {
    let mut digits = 1;
    while value >= 10 {
        value /= 10;
        digits += 1;
    }
    digits
}

fn html_escaped_metrics(text: &str) -> (usize, usize) {
    let mut utf16 = 0;
    let mut json_bytes = 0;
    for ch in text.chars() {
        match ch {
            '&' => {
                utf16 += 5;
                json_bytes += 5;
            }
            '<' | '>' => {
                utf16 += 4;
                json_bytes += 4;
            }
            _ => {
                utf16 += ch.len_utf16();
                json_bytes += json_char_utf8_len(ch);
            }
        }
    }
    (utf16, json_bytes)
}

fn split_oversized_segment<'a>(
    output: &mut Vec<Unit<'a>>,
    text: &'a str,
    mode: ProtectionMode,
    budget: ChunkBudget,
) {
    let mut rest = text;
    while !rest.is_empty() {
        let mut trial = Vec::new();
        push_unit(&mut trial, rest, mode);
        if trial.iter().all(|unit| unit_within_budget(unit, budget)) {
            output.extend(trial);
            break;
        }
        let cut = choose_segment_cut(rest, mode, budget);
        debug_assert!(cut > 0 && cut <= rest.len());
        push_unit(output, &rest[..cut], mode);
        rest = &rest[cut..];
    }
}

fn choose_segment_cut(slice: &str, mode: ProtectionMode, budget: ChunkBudget) -> usize {
    let ranges = protected_ranges(slice);
    let prefix_len = if mode == ProtectionMode::PlainText && !ranges.is_empty() {
        plain_placeholder_prefix(slice).len()
    } else {
        4
    };
    let mut index = 0;
    let mut protection = 0;
    let mut utf16 = 0usize;
    // Account for surrounding JSON quotes `""`.
    let mut json_bytes = 2usize;
    let mut cjk = 0usize;

    let mut best_sentence = 0usize;
    let mut best_clause = 0usize;
    let mut best_space = 0usize;
    let mut best_char = 0usize;

    let fits = |next_utf16: usize, next_bytes: usize, next_cjk: usize| -> bool {
        next_utf16 <= budget.max_utf16_per_segment
            && budget
                .max_utf8_bytes_per_segment
                .is_none_or(|limit| next_bytes <= limit)
            && budget
                .max_cjk_per_segment
                .is_none_or(|limit| next_cjk <= limit)
    };

    while index < slice.len() {
        if let Some(range) = ranges.get(protection) {
            if index == range.start {
                let raw = &slice[range.clone()];
                let digits = decimal_digits(protection);
                let (add_utf16, add_bytes, add_cjk) = match mode {
                    ProtectionMode::Html => {
                        let (esc_u16, esc_bytes) = html_escaped_metrics(raw);
                        // `<span translate="no" id="nami-code-{n}">` (39 + digits UTF-16; +4 JSON quote escapes) + `</span>` (7)
                        (
                            46 + digits + esc_u16,
                            50 + digits + esc_bytes,
                            count_cjk_chars(raw),
                        )
                    }
                    ProtectionMode::PlainText => {
                        let token_len = prefix_len + 2 + digits;
                        (token_len, token_len, 0)
                    }
                };
                if !fits(utf16 + add_utf16, json_bytes + add_bytes, cjk + add_cjk) {
                    if best_sentence > 0 {
                        return best_sentence;
                    }
                    if best_clause > 0 {
                        return best_clause;
                    }
                    if best_space > 0 {
                        return best_space;
                    }
                    if best_char > 0 {
                        return best_char;
                    }
                    return range.end;
                }
                utf16 += add_utf16;
                json_bytes += add_bytes;
                cjk += add_cjk;
                index = range.end;
                protection += 1;
                best_char = index;
                continue;
            }
        }
        let ch = slice[index..].chars().next().unwrap();
        let next_index = index + ch.len_utf8();
        let (add_utf16, add_bytes) = match (mode, ch) {
            (ProtectionMode::Html, '&') => (5, 5),
            (ProtectionMode::Html, '<' | '>') => (4, 4),
            _ => (ch.len_utf16(), json_char_utf8_len(ch)),
        };
        let add_cjk = usize::from(is_cjk_char(ch));
        if !fits(utf16 + add_utf16, json_bytes + add_bytes, cjk + add_cjk) {
            if best_sentence > 0 {
                return best_sentence;
            }
            if best_clause > 0 {
                return best_clause;
            }
            if best_space > 0 {
                return best_space;
            }
            if best_char > 0 {
                return best_char;
            }
            return next_index;
        }
        utf16 += add_utf16;
        json_bytes += add_bytes;
        cjk += add_cjk;
        index = next_index;
        best_char = index;
        let sentence_end = matches!(ch, '。' | '！' | '？' | '!' | '?')
            || ch == '.'
                && (index == slice.len() || slice[index..].starts_with(char::is_whitespace))
                && !abbreviation(&slice[..index]);
        if sentence_end {
            best_sentence = index;
        } else if matches!(ch, '，' | ',' | '；' | ';' | '：' | ':' | '、' | '—' | '–') {
            best_clause = index;
        } else if ch.is_whitespace() {
            best_space = index;
        }
    }
    slice.len()
}

pub(super) fn plan_batches(
    prepared: &[&str],
    budget: ChunkBudget,
    envelope_overhead_bytes: usize,
) -> Vec<Vec<usize>> {
    let mut result = Vec::new();
    let mut batch = Vec::new();
    let mut utf16 = 0usize;
    let mut utf8_bytes = envelope_overhead_bytes;
    for (index, item) in prepared.iter().enumerate() {
        if item.trim().is_empty() {
            continue;
        }
        let next_utf16 = item.encode_utf16().count();
        // +1 accounts for the comma separating elements in the JSON array.
        let next_bytes = json_string_utf8_bytes(item) + 1;
        let exceeds_count = batch.len() >= budget.max_units_per_batch;
        let exceeds_utf16 = utf16 + next_utf16 > budget.max_utf16_per_batch;
        let exceeds_bytes = budget
            .max_utf8_bytes_per_batch
            .is_some_and(|limit| utf8_bytes + next_bytes > limit);
        if !batch.is_empty() && (exceeds_count || exceeds_utf16 || exceeds_bytes) {
            result.push(std::mem::take(&mut batch));
            utf16 = 0;
            utf8_bytes = envelope_overhead_bytes;
        }
        batch.push(index);
        utf16 += next_utf16;
        utf8_bytes += next_bytes;
    }
    if !batch.is_empty() {
        result.push(batch);
    }
    result
}

fn fence_marker(line: &str) -> Option<(u8, usize, &str)> {
    let line = line.trim_start();
    let character = *line.as_bytes().first()?;
    if !matches!(character, b'`' | b'~') {
        return None;
    }
    let width = line.bytes().take_while(|byte| *byte == character).count();
    (width >= 3).then(|| (character, width, &line[width..]))
}

fn literal<'a>(result: &mut Vec<Unit<'a>>, original: &'a str, mode: ProtectionMode) {
    if !original.is_empty() {
        result.push(Unit {
            original,
            prepared: String::new(),
            translate: false,
            mode,
            placeholder_prefix: String::new(),
            protections: Vec::new(),
            cell_index: None,
        });
    }
}

fn split_line<'a>(result: &mut Vec<Unit<'a>>, line: &'a str, auto: bool, mode: ProtectionMode) {
    let ranges = protected_ranges(line);
    let mut start = 0;
    let mut index = 0;
    let mut protection = 0;
    while index < line.len() {
        if let Some(range) = ranges.get(protection) {
            if index == range.start {
                index = range.end;
                protection += 1;
                continue;
            }
        }
        let character = line[index..].chars().next().unwrap();
        index += character.len_utf8();
        let sentence_end = matches!(character, '。' | '！' | '？' | '!' | '?')
            || character == '.'
                && (index == line.len() || line[index..].starts_with(char::is_whitespace))
                && !abbreviation(&line[..index]);
        if auto && sentence_end {
            while index < line.len() {
                let closing = line[index..].chars().next().unwrap();
                if !matches!(
                    closing,
                    '.' | '!' | '?' | '。' | '！' | '？' | '\'' | '"' | '’' | '”' | ')' | ']' | '}'
                ) {
                    break;
                }
                index += closing.len_utf8();
            }
            push_unit(result, &line[start..index], mode);
            start = index;
        }
    }
    push_unit(result, &line[start..], mode);
}

fn abbreviation(prefix: &str) -> bool {
    let bytes = prefix.as_bytes();
    let mut start = bytes.len();
    while start > 0
        && bytes.len() - start < 8
        && (bytes[start - 1].is_ascii_alphabetic() || bytes[start - 1] == b'.')
    {
        start -= 1;
    }
    let word = prefix[start..].to_ascii_lowercase();
    matches!(
        word.as_str(),
        "mr." | "mrs." | "ms." | "dr." | "prof." | "sr." | "jr." | "e.g." | "i.e." | "vs." | "etc."
    ) || word.len() == 2 && word.as_bytes()[0].is_ascii_alphabetic()
}

fn plain_placeholder_prefix(body: &str) -> String {
    let lower = body.to_ascii_lowercase();
    let mut prefix = String::from("NAMI");
    while lower.contains(&prefix.to_ascii_lowercase()) {
        prefix.push('X');
    }
    prefix
}

fn push_unit<'a>(result: &mut Vec<Unit<'a>>, text: &'a str, mode: ProtectionMode) {
    let body = text.trim();
    if body.is_empty() {
        literal(result, text, mode);
        return;
    }
    let leading = text.len() - text.trim_start().len();
    literal(result, &text[..leading], mode);
    let ranges = protected_ranges(body);
    let mut prepared = String::new();
    let mut protections = Vec::with_capacity(ranges.len());
    let placeholder_prefix = if mode == ProtectionMode::PlainText && !ranges.is_empty() {
        plain_placeholder_prefix(body)
    } else {
        String::new()
    };
    let mut cursor = 0;
    let mut has_letters = false;
    for range in ranges {
        let ordinary = &body[cursor..range.start];
        has_letters |= ordinary.chars().any(char::is_alphabetic);
        let original = &body[range.clone()];
        match mode {
            ProtectionMode::Html => {
                escape_into(&mut prepared, ordinary);
                prepared.push_str(&format!(
                    "<span translate=\"no\" id=\"nami-code-{}\">",
                    protections.len()
                ));
                escape_into(&mut prepared, original);
                prepared.push_str("</span>");
            }
            ProtectionMode::PlainText => {
                prepared.push_str(ordinary);
                prepared.push('[');
                prepared.push_str(&placeholder_prefix);
                prepared.push_str(&protections.len().to_string());
                prepared.push(']');
            }
        }
        protections.push(original);
        cursor = range.end;
    }
    let ordinary = &body[cursor..];
    has_letters |= ordinary.chars().any(char::is_alphabetic);
    match mode {
        ProtectionMode::Html => escape_into(&mut prepared, ordinary),
        ProtectionMode::PlainText => prepared.push_str(ordinary),
    }
    result.push(Unit {
        original: body,
        prepared,
        translate: has_letters,
        mode,
        placeholder_prefix,
        protections,
        cell_index: None,
    });
    literal(result, &text[leading + body.len()..], mode);
}

fn escape_into(output: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
}

fn protected_ranges(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut runs = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'`' {
            let start = index;
            while bytes.get(index) == Some(&b'`') {
                index += 1;
            }
            runs.push((start, index));
        } else {
            index += 1;
        }
    }
    let mut next_by_width = HashMap::new();
    let mut ends = HashMap::new();
    for &(start, end) in runs.iter().rev() {
        if let Some(&(_, closing_end)) = next_by_width.get(&(end - start)) {
            ends.insert(start, closing_end);
        }
        next_by_width.insert(end - start, (start, end));
    }
    let mut ranges = Vec::new();
    index = 0;
    while index < bytes.len() {
        let end = ends
            .get(&index)
            .copied()
            .or_else(|| url_end(text, index))
            .or_else(|| command_end(text, index));
        if let Some(end) = end {
            ranges.push(index..end);
            index = end;
        } else {
            index += text[index..].chars().next().unwrap().len_utf8();
        }
    }
    ranges
}

fn token_boundary(text: &str, index: usize) -> bool {
    index == 0
        || text[..index]
            .chars()
            .next_back()
            .is_some_and(|character| !character.is_ascii_alphanumeric() && character != '_')
}

fn url_end(text: &str, index: usize) -> Option<usize> {
    let rest = &text[index..];
    if !token_boundary(text, index)
        || !["https://", "http://", "www."]
            .iter()
            .any(|prefix| rest.starts_with(prefix))
    {
        return None;
    }
    let mut end = index;
    for character in rest.chars() {
        if character.is_whitespace()
            || matches!(
                character,
                '<' | '>' | '"' | '\'' | '`' | '。' | '！' | '？' | '，' | '；'
            )
        {
            break;
        }
        end += character.len_utf8();
    }
    let mut balance = [0_i32; 3];
    for byte in text[index..end].bytes() {
        match byte {
            b'(' => balance[0] += 1,
            b')' => balance[0] -= 1,
            b'[' => balance[1] += 1,
            b']' => balance[1] -= 1,
            b'{' => balance[2] += 1,
            b'}' => balance[2] -= 1,
            _ => {}
        }
    }
    while end > index {
        match text.as_bytes()[end - 1] {
            b'.' | b',' | b'!' | b'?' | b';' | b':' => end -= 1,
            byte @ (b')' | b']' | b'}') => {
                let kind = match byte {
                    b')' => 0,
                    b']' => 1,
                    _ => 2,
                };
                if balance[kind] >= 0 {
                    break;
                }
                balance[kind] += 1;
                end -= 1;
            }
            _ => break,
        }
    }
    (end > index).then_some(end)
}

fn command_end(text: &str, index: usize) -> Option<usize> {
    if !token_boundary(text, index) {
        return None;
    }
    let rest = &text[index..];
    let executable = ["npm", "pnpm", "yarn"]
        .iter()
        .find(|name| rest.starts_with(**name))?;
    let mut end = index + executable.len();
    let whitespace = text[end..].len() - text[end..].trim_start_matches([' ', '\t']).len();
    if whitespace == 0 {
        return None;
    }
    end += whitespace;
    if !text[end..].starts_with("run") {
        return None;
    }
    end += 3;
    let whitespace = text[end..].len() - text[end..].trim_start_matches([' ', '\t']).len();
    if whitespace == 0 {
        return None;
    }
    end += whitespace;
    let script_start = end;
    while text.as_bytes().get(end).is_some_and(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b':' | b'.')
    }) {
        end += 1;
    }
    while end > script_start && text.as_bytes()[end - 1] == b'.' {
        end -= 1;
    }
    (end > script_start).then_some(end)
}

impl Unit<'_> {
    pub(super) fn restore(&self, translated: &str) -> Result<String, String> {
        if !self.translate {
            return Ok(self.original.to_string());
        }
        match self.mode {
            ProtectionMode::Html => self.restore_html(translated),
            ProtectionMode::PlainText => self.restore_plain_text(translated),
        }
    }

    fn restore_plain_text(&self, translated: &str) -> Result<String, String> {
        if self.protections.is_empty() {
            return Ok(translated.to_string());
        }
        let malformed = || "The translation service returned invalid protected text.".to_string();
        let mut restored = String::with_capacity(translated.len());
        let mut cursor = 0;
        let mut seen = vec![false; self.protections.len()];
        let prefix = self.placeholder_prefix.as_str();
        while cursor < translated.len() {
            let Some((relative, open)) = translated[cursor..]
                .char_indices()
                .find(|&(_, ch)| matches!(ch, '[' | '［' | '【'))
            else {
                restored.push_str(&translated[cursor..]);
                break;
            };
            let start = cursor + relative;
            let after_open = start + open.len_utf8();
            let rest = &translated[after_open..];
            if let Some(after_prefix) = rest.strip_prefix(prefix) {
                let digits_len = after_prefix
                    .bytes()
                    .take_while(|byte| byte.is_ascii_digit())
                    .count();
                if digits_len > 0 {
                    let after_digits = &after_prefix[digits_len..];
                    let expected_close = match open {
                        '[' => ']',
                        '［' => '］',
                        '【' => '】',
                        _ => unreachable!(),
                    };
                    if let Some(close) = after_digits
                        .chars()
                        .next()
                        .filter(|&ch| ch == expected_close || matches!(ch, ']' | '］' | '】'))
                    {
                        let digits = &after_prefix[..digits_len];
                        let index = digits.parse::<usize>().map_err(|_| malformed())?;
                        if digits != index.to_string()
                            || seen.get(index).is_none_or(|already| *already)
                        {
                            return Err(malformed());
                        }
                        restored.push_str(&translated[cursor..start]);
                        restored.push_str(self.protections[index]);
                        seen[index] = true;
                        cursor = after_open + prefix.len() + digits_len + close.len_utf8();
                        continue;
                    }
                }
            }
            restored.push_str(&translated[cursor..after_open]);
            cursor = after_open;
        }
        if seen.iter().any(|seen| !seen) {
            return Err(malformed());
        }
        Ok(restored)
    }

    fn restore_html(&self, translated: &str) -> Result<String, String> {
        let malformed = || "The translation service returned invalid protected text.".to_string();
        let mut restored = String::new();
        let mut cursor = 0;
        let mut seen = vec![false; self.protections.len()];
        while let Some(relative) = translated[cursor..].find('<') {
            let opening = cursor + relative;
            restored.push_str(&html_escape::decode_html_entities(
                &translated[cursor..opening],
            ));
            let tag_end = translated[opening..]
                .find('>')
                .map(|relative| opening + relative)
                .ok_or_else(malformed)?;
            let id = protection_id(&translated[opening + 1..tag_end]).ok_or_else(malformed)?;
            let index = id
                .strip_prefix("nami-code-")
                .and_then(|index| index.parse::<usize>().ok())
                .ok_or_else(malformed)?;
            if id != format!("nami-code-{index}") || seen.get(index).is_none_or(|seen| *seen) {
                return Err(malformed());
            }
            let content_start = tag_end + 1;
            let closing = translated[content_start..]
                .find('<')
                .map(|relative| content_start + relative)
                .ok_or_else(malformed)?;
            let close_end = translated[closing..]
                .find('>')
                .map(|relative| closing + relative)
                .ok_or_else(malformed)?;
            if !translated[closing + 1..close_end]
                .trim()
                .eq_ignore_ascii_case("/span")
            {
                return Err(malformed());
            }
            restored.push_str(self.protections[index]);
            seen[index] = true;
            cursor = close_end + 1;
        }
        if seen.iter().any(|seen| !seen) {
            return Err(malformed());
        }
        restored.push_str(&html_escape::decode_html_entities(&translated[cursor..]));
        Ok(restored)
    }
}

fn protection_id(tag: &str) -> Option<&str> {
    let tag = tag.trim();
    if !tag.get(..4)?.eq_ignore_ascii_case("span") {
        return None;
    }
    let mut attributes = &tag[4..];
    if !attributes.starts_with(char::is_whitespace) {
        return None;
    }
    let mut id = None;
    let mut translate_seen = false;
    loop {
        attributes = attributes.trim_start();
        if attributes.is_empty() {
            return id;
        }
        let name_end = attributes.find(|character: char| !character.is_ascii_alphabetic())?;
        let name = &attributes[..name_end];
        attributes = attributes[name_end..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start();
        let quote = attributes.chars().next()?;
        if !matches!(quote, '\'' | '"') {
            return None;
        }
        attributes = &attributes[1..];
        let value_end = attributes.find(quote)?;
        let value = &attributes[..value_end];
        attributes = &attributes[value_end + 1..];
        if !attributes.is_empty() && !attributes.starts_with(char::is_whitespace) {
            return None;
        }
        if name.eq_ignore_ascii_case("id") && id.is_none() {
            id = Some(value);
        } else if name.eq_ignore_ascii_case("translate")
            && !translate_seen
            && value.eq_ignore_ascii_case("no")
        {
            translate_seen = true;
        } else {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn translated(text: &str, auto: bool) -> Vec<String> {
        units(text, auto)
            .into_iter()
            .filter(|unit| unit.translate)
            .map(|unit| unit.original.to_string())
            .collect()
    }

    #[test]
    fn separates_natural_sentences_without_splitting_scripts() {
        assert_eq!(
            translated(
                "今天的会议取消了。Please bring the report. 明日の会議は中止です。",
                true
            ),
            [
                "今天的会议取消了。",
                "Please bring the report.",
                "明日の会議は中止です。"
            ]
        );
        assert_eq!(
            translated("请检查dependency array，然后执行命令。", true),
            ["请检查dependency array，然后执行命令。"]
        );
    }

    #[test]
    fn manual_source_keeps_paragraph_context() {
        assert_eq!(
            translated("中文。English.\nNext line!", false),
            ["中文。English.", "Next line!"]
        );
    }

    #[test]
    fn preserves_crlf_blank_lines_and_whitespace_exactly() {
        let original = "  中文。 \t\r\n\r\n  English!  \n";
        let units = units(original, true);
        assert_eq!(
            units.iter().map(|unit| unit.original).collect::<String>(),
            original
        );
        assert_eq!(translated(original, true), ["中文。", "English!"]);
        assert!(units
            .iter()
            .filter(|unit| !unit.translate)
            .all(|unit| unit.restore("ignored").unwrap() == unit.original));
    }

    #[test]
    fn abbreviations_and_decimals_do_not_create_false_sentences() {
        assert_eq!(
            translated(
                "Dr. Smith met Mr. Jones, e.g. at 3.14 pm. Next sentence.",
                true
            ),
            [
                "Dr. Smith met Mr. Jones, e.g. at 3.14 pm.",
                "Next sentence."
            ]
        );
    }

    #[test]
    fn protects_urls_without_splitting_their_dots_or_query() {
        let units = units("Visit https://example.com/a?q=x.y. Then return.", true);
        let first = units.iter().find(|unit| unit.translate).unwrap();
        assert_eq!(first.original, "Visit https://example.com/a?q=x.y.");
        assert!(first
            .prepared
            .contains("id=\"nami-code-0\">https://example.com/a?q=x.y</span>."));
    }

    #[test]
    fn fenced_code_is_literal_including_unclosed_fences() {
        for input in [
            "```rust\nlet x = 1.0;\n```\nTranslate this.",
            "~~~\ncode!\n~~~\nTranslate this.",
        ] {
            assert_eq!(translated(input, true), ["Translate this."]);
            assert_eq!(
                units(input, true)
                    .iter()
                    .map(|unit| unit.original)
                    .collect::<String>(),
                input
            );
        }
        assert_eq!(
            translated("Before.\n```\nNever translate this.", true),
            ["Before."]
        );
    }

    #[test]
    fn inline_code_retains_backticks_and_modified_response_content() {
        let units = units("请执行 `npm run build`。", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert_eq!(
            unit.restore("Run <span translate=\"no\" id=\"nami-code-0\">\"npm run\"</span>.")
                .unwrap(),
            "Run `npm run build`."
        );
    }

    #[test]
    fn multiple_backticks_protect_embedded_single_backticks() {
        let units = units("Use ``a ` b`` safely.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert_eq!(unit.restore(&unit.prepared).unwrap(), unit.original);
        assert!(unit.prepared.contains(">``a ` b``</span>"));
    }

    #[test]
    fn npm_pnpm_and_yarn_commands_keep_the_whole_script_name() {
        for command in ["npm run build", "pnpm run test:ui", "yarn run lint-check"] {
            let text = format!("请执行 {command}。");
            let units = units(&text, true);
            let unit = units.iter().find(|unit| unit.translate).unwrap();
            assert!(unit.prepared.contains(&format!(">{command}</span>")));
            assert_eq!(unit.restore(&unit.prepared).unwrap(), text);
        }
    }

    #[test]
    fn literal_code_urls_numbers_and_symbols_do_not_need_network() {
        for text in [
            "12345 2026-11-17",
            "`npm run build`",
            "npm run build",
            "https://example.com/path",
            "😀✨",
        ] {
            assert!(
                units(text, true).iter().all(|unit| !unit.translate),
                "{text}"
            );
        }
    }

    #[test]
    fn escapes_user_html_and_decodes_once() {
        let units = units("Use <script>alert(1)</script> &lt;tag&gt;.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert!(!unit.prepared.contains("<script>"));
        assert_eq!(unit.restore(&unit.prepared).unwrap(), unit.original);
    }

    #[test]
    fn escaped_fake_protection_ids_are_plain_text() {
        let input = "Keep <span id=\"nami-code-0\">fake</span> and `real`.";
        let units = units(input, true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert_eq!(unit.restore(&unit.prepared).unwrap(), input);
    }

    #[test]
    fn rejects_missing_duplicate_or_unknown_protections() {
        let units = units("Use `first` and `second`.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        for response in [
            "Use no code.",
            "<span id='nami-code-00'>a</span><span id='nami-code-1'>b</span>",
            "<span id='nami-code-18446744073709551616000'>a</span>",
            "<span id=\"nami-code-0\">a</span><span id=\"nami-code-0\">b</span>",
            "<span id=\"nami-code-0\">a</span><span id=\"nami-code-9\">b</span>",
        ] {
            assert!(unit.restore(response).is_err(), "{response}");
        }
    }

    #[test]
    fn restores_reordered_protections_in_the_translated_order() {
        let units = units("Use `first` and `second`.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        let response = "Before <span id='nami-code-1'>modified second</span>, put <span id='nami-code-0'>modified first</span>.";
        assert_eq!(
            unit.restore(response).unwrap(),
            "Before `second`, put `first`."
        );
    }

    #[test]
    fn rejects_unclosed_nested_or_unapproved_html() {
        let units = units("Use `code`.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        for response in [
            "<span id=\"nami-code-0\">code",
            "<script>x</script>",
            "<b>text</b>",
            "<span id=\"nami-code-0\" onclick=\"x\">code</span>",
            "<span id=\"nami-code-0\"><span>code</span></span>",
        ] {
            assert!(unit.restore(response).is_err(), "{response}");
        }
    }

    #[test]
    fn supports_safe_attribute_order_and_single_quotes() {
        let units = units("Use `code`.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert_eq!(
            unit.restore("Use <span id='nami-code-0' translate='no'>modified</span>.")
                .unwrap(),
            "Use `code`."
        );
    }

    #[test]
    fn protected_entities_are_never_decoded_twice() {
        let units = units("Use `&lt;tag&gt;` &amp; text.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert_eq!(unit.restore(&unit.prepared).unwrap(), unit.original);
    }

    #[test]
    fn empty_and_unicode_inputs_never_lose_bytes() {
        for input in [
            "",
            "\r",
            "中文😀。\r\nمرحبا!",
            "é e\u{301}\tहिन्दी।",
            "`unclosed 中文。",
        ] {
            assert_eq!(
                units(input, true)
                    .iter()
                    .map(|unit| unit.original)
                    .collect::<String>(),
                input
            );
        }
    }

    #[test]
    fn fenced_content_does_not_close_on_shorter_or_inline_markers() {
        let text = "````\n```\nnot closed.\n````\nAfter.";
        assert_eq!(translated(text, true), ["After."]);
        assert_eq!(
            translated("Before ``` inline. After.", true),
            ["Before ``` inline.", "After."]
        );
    }

    #[test]
    fn valid_parentheses_inside_urls_remain_protected() {
        let units = units("Visit https://example.com/wiki/Test_(example). Done.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert!(unit
            .prepared
            .contains(">https://example.com/wiki/Test_(example)</span>."));
        assert_eq!(unit.restore(&unit.prepared).unwrap(), unit.original);
    }

    #[test]
    fn sentence_marks_inside_inline_code_are_not_boundaries() {
        assert_eq!(
            translated("Run `a.b! c? 中文。` now. Next.", true),
            ["Run `a.b! c? 中文。` now.", "Next."]
        );
    }

    #[test]
    fn empty_whitespace_and_lone_cr_are_literal() {
        for text in ["", " \t\r\n", "\r\r", "\n\n"] {
            let units = units(text, true);
            assert!(units.iter().all(|unit| !unit.translate));
            assert_eq!(
                units.iter().map(|unit| unit.original).collect::<String>(),
                text
            );
        }
    }

    #[test]
    fn rejects_duplicate_attributes_and_unquoted_ids() {
        let units = units("Use `code`.", true);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        for response in [
            "<span id='nami-code-0' id='nami-code-0'>x</span>",
            "<span id=nami-code-0>x</span>",
            "<span id='nami-code-0' translate='yes'>x</span>",
        ] {
            assert!(unit.restore(response).is_err());
        }
    }

    #[test]
    fn large_unicode_and_code_input_preserves_all_ranges() {
        let input = "中文。 Run `a < b && c` now!\r\n".repeat(2000);
        let units = units(&input, true);
        assert_eq!(
            units.iter().map(|unit| unit.original).collect::<String>(),
            input
        );
        for unit in units.iter().filter(|unit| unit.translate) {
            assert_eq!(unit.restore(&unit.prepared).unwrap(), unit.original);
        }
    }

    #[test]
    fn plain_text_mode_protects_code_and_urls_without_html_tags_or_entity_escaping() {
        let input =
            "Check `npm run build`, visit https://example.com/a?x=1&y=2, and keep a < b & c > d.";
        let units = units_with_mode(input, true, ProtectionMode::PlainText);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert!(!unit.prepared.contains("<span"));
        assert!(!unit.prepared.contains("&lt;"));
        assert!(!unit.prepared.contains("&amp;"));
        assert!(unit.prepared.contains("[NAMI0]"));
        assert!(unit.prepared.contains("[NAMI1]"));
        assert_eq!(
            unit.restore("检查【NAMI1】，运行［NAMI0］，保留 a < b & c > d。")
                .unwrap(),
            "检查https://example.com/a?x=1&y=2，运行`npm run build`，保留 a < b & c > d。"
        );
        assert!(unit.restore("检查[NAMI0]，缺少第二个。").is_err());
        assert!(unit.restore("检查[NAMI0][NAMI0][NAMI1]").is_err());
        assert!(unit.restore("检查[NAMI0][NAMI9]").is_err());
    }

    #[test]
    fn plain_text_mode_avoids_colliding_with_existing_nami_markers() {
        let input = "Keep [NAMI0] literal while protecting `git status`.";
        let units = units_with_mode(input, true, ProtectionMode::PlainText);
        let unit = units.iter().find(|unit| unit.translate).unwrap();
        assert!(unit.prepared.contains("[NAMI0]"));
        assert!(unit.prepared.contains("[NAMIX0]"));
        assert_eq!(
            unit.restore("保留 [NAMI0] 并保护 [NAMIX0]。").unwrap(),
            "保留 [NAMI0] 并保护 `git status`。"
        );
    }

    #[test]
    fn json_string_utf8_bytes_matches_serde_json_exactly() {
        for sample in [
            "",
            "hello world",
            "中文😀\n\r\t\"\\\x07",
            "<span translate=\"no\" id=\"nami-code-0\">npm run build</span>",
        ] {
            assert_eq!(
                json_string_utf8_bytes(sample),
                serde_json::to_string(sample).unwrap().len(),
                "{sample:?}"
            );
        }
    }

    #[test]
    fn units_for_budget_soft_splits_long_single_lines_without_breaking_protections() {
        let input = format!(
            "First clause with `npm run build` and https://example.com/a?x=1&y=2, {}",
            "word ".repeat(1_400)
        );
        assert!(input.encode_utf16().count() > 6_000);
        let budget = ChunkBudget {
            max_units_per_batch: 64,
            max_utf16_per_segment: 1_500,
            max_utf16_per_batch: 12_000,
            max_utf8_bytes_per_segment: None,
            max_utf8_bytes_per_batch: None,
            max_cjk_per_segment: None,
        };
        let split = units_for_budget(&input, false, ProtectionMode::PlainText, budget);
        assert_eq!(split.iter().map(|u| u.original).collect::<String>(), input);
        let translatable: Vec<_> = split.iter().filter(|u| u.translate).collect();
        assert!(translatable.len() >= 5);
        for unit in translatable {
            assert!(unit_within_budget(unit, budget));
            assert_eq!(unit.restore(&unit.prepared).unwrap(), unit.original);
        }
    }

    #[test]
    fn units_for_budget_enforces_cjk_and_utf8_byte_segment_limits() {
        let dense_code = "请执行 `a` 测试，".repeat(400);
        let google_budget = ChunkBudget {
            max_units_per_batch: 256,
            max_utf16_per_segment: 12_000,
            max_utf16_per_batch: 32_000,
            max_utf8_bytes_per_segment: Some(12_000),
            max_utf8_bytes_per_batch: Some(32_000),
            max_cjk_per_segment: None,
        };
        let google_units =
            units_for_budget(&dense_code, false, ProtectionMode::Html, google_budget);
        assert_eq!(
            google_units.iter().map(|u| u.original).collect::<String>(),
            dense_code
        );
        let prepared: Vec<&str> = google_units
            .iter()
            .map(|u| if u.translate { u.prepared.as_str() } else { "" })
            .collect();
        let batches = plan_batches(&prepared, google_budget, 64);
        assert!(!batches.is_empty());
        for batch in batches {
            let active: Vec<&str> = batch.iter().map(|&i| prepared[i]).collect();
            let serialized = serde_json::json!([[active, "auto", "en"], "te_lib"]).to_string();
            assert!(
                serialized.len() < 40_000,
                "Google batch serialized {} bytes >= 40,000",
                serialized.len()
            );
        }

        let zh_long = "今天天气很好，我们去公园散步。".repeat(120);
        let apple_high = ChunkBudget {
            max_units_per_batch: 16,
            max_utf16_per_segment: 1_500,
            max_utf16_per_batch: 3_000,
            max_utf8_bytes_per_segment: None,
            max_utf8_bytes_per_batch: None,
            max_cjk_per_segment: Some(600),
        };
        let apple_units = units_for_budget(&zh_long, false, ProtectionMode::PlainText, apple_high);
        assert_eq!(
            apple_units.iter().map(|u| u.original).collect::<String>(),
            zh_long
        );
        for unit in apple_units.iter().filter(|u| u.translate) {
            assert!(count_cjk_chars(unit.original) <= 600);
        }
    }

    #[test]
    fn validate_table_input_checks_dimensions_line_breaks_and_utf16_bounds() {
        let valid_csv = TableTranslationInput {
            format: TableFormat::Csv,
            rows: vec![
                vec!["Plan".into(), "Price".into()],
                vec!["Pro".into(), "$29".into()],
            ],
        };
        assert_eq!(
            validate_table_input(&valid_csv).unwrap(),
            TableLayout {
                format: TableFormat::Csv,
                row_count: 2,
                col_count: 2,
            }
        );

        let valid_single_row_tsv = TableTranslationInput {
            format: TableFormat::Tsv,
            rows: vec![vec!["A".into(), "B".into(), "C".into()]],
        };
        assert!(validate_table_input(&valid_single_row_tsv).is_ok());

        for invalid in [
            TableTranslationInput {
                format: TableFormat::Csv,
                rows: Vec::new(),
            },
            TableTranslationInput {
                format: TableFormat::Csv,
                rows: vec![vec!["A".into(), "B".into(), "C".into()]],
            },
            TableTranslationInput {
                format: TableFormat::Tsv,
                rows: vec![vec!["A".into(), "B".into()]],
            },
            TableTranslationInput {
                format: TableFormat::Csv,
                rows: vec![vec!["OnlyOneCol".into()], vec!["StillOne".into()]],
            },
            TableTranslationInput {
                format: TableFormat::Csv,
                rows: vec![vec!["A".into(), "B".into()], vec!["C".into()]],
            },
            TableTranslationInput {
                format: TableFormat::Tsv,
                rows: vec![vec!["A".into(), "B".into()]; MAX_TABLE_ROWS + 1],
            },
            TableTranslationInput {
                format: TableFormat::Tsv,
                rows: vec![vec!["X".into(); MAX_TABLE_COLS + 1]],
            },
        ] {
            assert_eq!(
                validate_table_input(&invalid).unwrap_err(),
                "invalid_argument"
            );
        }

        let too_many_utf16 = TableTranslationInput {
            format: TableFormat::Tsv,
            rows: vec![vec![
                "a".repeat(MAX_TABLE_UTF16 + 1),
                "b".into(),
                "c".into(),
            ]],
        };
        assert_eq!(
            validate_table_input(&too_many_utf16).unwrap_err(),
            "Text exceeds 100,000 UTF-16 characters."
        );

        let too_many_lines = TableTranslationInput {
            format: TableFormat::Tsv,
            rows: vec![vec![
                "x\n".repeat(MAX_TABLE_LOGICAL_LINES),
                "y".into(),
                "z".into(),
            ]],
        };
        assert_eq!(
            validate_table_input(&too_many_lines).unwrap_err(),
            "Text exceeds 2,000 lines."
        );
    }

    #[test]
    fn table_units_and_assembly_preserve_csv_and_tsv_round_trip() {
        let rows = vec![
            vec!["Plan".into(), "Price".into(), "Notes".into()],
            vec![
                "Starter, Basic".into(),
                "$9".into(),
                "Line 1\nSee https://example.com and `npm test`".into(),
            ],
            vec!["".into(), "100".into(), "Trailing space  ".into()],
        ];
        let base = table_units_with_mode(&rows, ProtectionMode::PlainText);
        // Pure numeric/currency cells and empty cells are skipped from translation requests.
        let translatable: Vec<&str> = base
            .iter()
            .filter(|unit| unit.translate)
            .map(|unit| unit.original)
            .collect();
        assert_eq!(
            translatable,
            vec![
                "Plan",
                "Price",
                "Notes",
                "Starter, Basic",
                "Line 1",
                "See https://example.com and `npm test`",
                "Trailing space",
            ]
        );

        let translated_units: Vec<String> = base
            .iter()
            .map(|unit| {
                if !unit.translate {
                    return unit.original.to_string();
                }
                match unit.original {
                    "Plan" => "方案".into(),
                    "Price" => "价格".into(),
                    "Notes" => "备注".into(),
                    "Starter, Basic" => "入门版，基础，含 \"引号\"".into(),
                    "Line 1" => "第一行, 带英文逗号".into(),
                    s if s.starts_with("See ") => unit
                        .restore(&unit.prepared.replace("See ", "查看 "))
                        .unwrap(),
                    "Trailing space" => "\u{3000}带全角空格".into(),
                    other => other.into(),
                }
            })
            .collect();

        let csv = assemble_translated_units(
            &base,
            &translated_units,
            Some(TableLayout {
                format: TableFormat::Csv,
                row_count: 3,
                col_count: 3,
            }),
        );
        // English commas, quotes, newlines, and leading/trailing Unicode whitespace are RFC 4180 quoted.
        assert_eq!(
            csv,
            concat!(
                "方案,价格,备注\n",
                "\"入门版，基础，含 \"\"引号\"\"\",$9,\"第一行, 带英文逗号\n查看 https://example.com and `npm test`\"\n",
                ",100,\"\u{3000}带全角空格  \"",
            )
        );

        // Trailing empty column in TSV and oversized-cell split reassembly.
        let long_cell = "alpha ".repeat(400);
        let tsv_rows = vec![
            vec!["Name".into(), "Detail".into(), "".into()],
            vec!["Item\t1".into(), long_cell.clone(), "".into()],
        ];
        let tsv_base = table_units_with_mode(&tsv_rows, ProtectionMode::Html);
        let budget = ChunkBudget {
            max_units_per_batch: 16,
            max_utf16_per_segment: 800,
            max_utf16_per_batch: 4_000,
            max_utf8_bytes_per_segment: None,
            max_utf8_bytes_per_batch: None,
            max_cjk_per_segment: None,
        };
        let split_units = units_for_budget_from_base(&tsv_base, ProtectionMode::Html, budget);
        assert!(split_units.len() > tsv_base.len());
        let passthrough: Vec<String> = split_units.iter().map(|u| u.original.to_string()).collect();
        let tsv = assemble_translated_units(
            &split_units,
            &passthrough,
            Some(TableLayout {
                format: TableFormat::Tsv,
                row_count: 2,
                col_count: 3,
            }),
        );
        assert_eq!(tsv, format!("Name\tDetail\t\n\"Item\t1\"\t{long_cell}\t"));
    }
}
