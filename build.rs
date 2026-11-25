use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[derive(Debug)]
struct Violation {
    path: PathBuf,
    line: usize,
    column: usize,
    reason: &'static str,
}

#[derive(Debug)]
struct IdentSpan<'a> {
    path: &'a Path,
    bytes: &'a [u8],
    start: usize,
    end: usize,
    word: &'a [u8],
    line: usize,
    column: usize,
}

fn main() -> ExitCode {
    let manifest_dir = match std::env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(err) => {
            write_stderr(&format!("policy guard failed: {err}"));
            return ExitCode::FAILURE;
        }
    };

    let mut files = Vec::new();
    let build_script = manifest_dir.join("build.rs");
    if build_script.is_file() {
        files.push(build_script);
    }

    for folder in ["src", "tests"] {
        let dir = manifest_dir.join(folder);
        println!("cargo::rerun-if-changed={}", dir.display());
        if dir.is_dir()
            && let Err(err) = collect_rust_files(&dir, &mut files)
        {
            write_stderr(&format!(
                "policy guard failed scanning {}: {err}",
                dir.display()
            ));
            return ExitCode::FAILURE;
        }
    }

    files.sort();
    let mut violations = Vec::new();

    for file in &files {
        println!("cargo::rerun-if-changed={}", file.display());
        match fs::read_to_string(file) {
            Ok(source) => inspect_source(file, &source, &mut violations),
            Err(err) => {
                write_stderr(&format!(
                    "policy guard failed reading {}: {err}",
                    file.display()
                ));
                return ExitCode::FAILURE;
            }
        }
    }

    if violations.is_empty() {
        return ExitCode::SUCCESS;
    }

    for violation in &violations {
        write_stderr(&format!(
            "source policy violation at {}:{}:{}: {}",
            violation.path.display(),
            violation.line,
            violation.column,
            violation.reason
        ));
    }

    ExitCode::FAILURE
}

fn write_stderr(message: &str) {
    let mut stderr = io::stderr().lock();
    let _write_result = writeln!(stderr, "{message}");
}

fn collect_rust_files(dir: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            println!("cargo::rerun-if-changed={}", path.display());
            collect_rust_files(&path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

#[derive(Debug)]
struct Cursor {
    index: usize,
    line: usize,
    column: usize,
}

fn inspect_source(path: &Path, source: &str, violations: &mut Vec<Violation>) {
    let bytes = source.as_bytes();
    let mut cursor = Cursor {
        index: 0,
        line: 1,
        column: 1,
    };

    while let Some(&byte) = bytes.get(cursor.index) {
        if byte == b'\n' {
            cursor.index += 1;
            cursor.line += 1;
            cursor.column = 1;
            continue;
        }

        if try_advance_literal(bytes, &mut cursor) {
            continue;
        }

        if try_record_comment(path, bytes, &mut cursor, violations) {
            continue;
        }

        if byte == b'#' && matches_lint_suppression_attribute(bytes, cursor.index) {
            violations.push(Violation {
                path: path.to_path_buf(),
                line: cursor.line,
                column: cursor.column,
                reason: "lint suppression attributes (allow/expect) are forbidden",
            });
        }

        if is_ident_start(byte) {
            scan_identifier(path, bytes, &mut cursor, violations);
            continue;
        }

        cursor.index += 1;
        cursor.column += 1;
    }
}

fn try_advance_literal(bytes: &[u8], cursor: &mut Cursor) -> bool {
    if let Some((next_index, next_line, next_col)) =
        try_skip_raw_string(bytes, cursor.index, cursor.line, cursor.column)
    {
        cursor.index = next_index;
        cursor.line = next_line;
        cursor.column = next_col;
        return true;
    }

    if is_quoted_string_start(bytes, cursor.index) {
        let start = if bytes.get(cursor.index) == Some(&b'"') {
            cursor.index + 1
        } else {
            cursor.index + 2
        };
        let (next_index, next_line, next_col) = skip_quoted_string(
            bytes,
            start,
            cursor.line,
            cursor.column + (start - cursor.index),
        );
        cursor.index = next_index;
        cursor.line = next_line;
        cursor.column = next_col;
        return true;
    }

    if let Some((next_index, next_line, next_col)) =
        try_skip_char_literal(bytes, cursor.index, cursor.line, cursor.column)
    {
        cursor.index = next_index;
        cursor.line = next_line;
        cursor.column = next_col;
        return true;
    }

    false
}

fn try_record_comment(
    path: &Path,
    bytes: &[u8],
    cursor: &mut Cursor,
    violations: &mut Vec<Violation>,
) -> bool {
    if bytes.get(cursor.index) != Some(&b'/') {
        return false;
    }

    if bytes.get(cursor.index + 1) == Some(&b'/') {
        violations.push(Violation {
            path: path.to_path_buf(),
            line: cursor.line,
            column: cursor.column,
            reason: "line comments are forbidden",
        });
        while let Some(&current) = bytes.get(cursor.index) {
            if current == b'\n' {
                break;
            }
            cursor.index += 1;
            cursor.column += 1;
        }
        return true;
    }

    if bytes.get(cursor.index + 1) == Some(&b'*') {
        violations.push(Violation {
            path: path.to_path_buf(),
            line: cursor.line,
            column: cursor.column,
            reason: "block comments are forbidden",
        });
        let (next_index, next_line, next_col) =
            skip_block_comment(bytes, cursor.index + 2, cursor.line, cursor.column + 2);
        cursor.index = next_index;
        cursor.line = next_line;
        cursor.column = next_col;
        return true;
    }

    false
}

fn scan_identifier(
    path: &Path,
    bytes: &[u8],
    cursor: &mut Cursor,
    violations: &mut Vec<Violation>,
) {
    let start = cursor.index;
    let start_col = cursor.column;
    while let Some(&current) = bytes.get(cursor.index) {
        if is_ident_continue(current) {
            cursor.index += 1;
            cursor.column += 1;
        } else {
            break;
        }
    }
    if let Some(word) = bytes.get(start..cursor.index) {
        let span = IdentSpan {
            path,
            bytes,
            start,
            end: cursor.index,
            word,
            line: cursor.line,
            column: start_col,
        };
        check_identifier(&span, violations);
    }
}

fn is_quoted_string_start(bytes: &[u8], index: usize) -> bool {
    let Some(&byte) = bytes.get(index) else {
        return false;
    };
    if byte == b'"' {
        return true;
    }
    (byte == b'b' || byte == b'c')
        && bytes.get(index + 1) == Some(&b'"')
        && !prev_is_ident_continue(bytes, index)
}

fn prev_is_ident_continue(bytes: &[u8], index: usize) -> bool {
    index
        .checked_sub(1)
        .and_then(|prev| bytes.get(prev))
        .is_some_and(|&byte| is_ident_continue(byte))
}

fn try_skip_raw_string(
    bytes: &[u8],
    index: usize,
    line: usize,
    column: usize,
) -> Option<(usize, usize, usize)> {
    if prev_is_ident_continue(bytes, index) {
        return None;
    }

    let &first = bytes.get(index)?;
    let prefix_len = if first == b'r' {
        1usize
    } else if (first == b'b' || first == b'c') && bytes.get(index + 1) == Some(&b'r') {
        2usize
    } else {
        return None;
    };

    let mut pos = index + prefix_len;
    let mut hashes = 0usize;
    while bytes.get(pos) == Some(&b'#') {
        hashes += 1;
        pos += 1;
    }

    if bytes.get(pos) != Some(&b'"') {
        return None;
    }

    pos += 1;
    let mut cur_line = line;
    let mut cur_col = column + (pos - index);

    while let Some(&byte) = bytes.get(pos) {
        if byte == b'\n' {
            pos += 1;
            cur_line += 1;
            cur_col = 1;
            continue;
        }
        if byte == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(pos + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                let end = pos + 1 + hashes;
                return Some((end, cur_line, cur_col + 1 + hashes));
            }
        }
        pos += 1;
        cur_col += 1;
    }

    Some((pos, cur_line, cur_col))
}

fn skip_quoted_string(
    bytes: &[u8],
    mut index: usize,
    mut line: usize,
    mut column: usize,
) -> (usize, usize, usize) {
    let mut escaped = false;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\n' {
            index += 1;
            line += 1;
            column = 1;
            escaped = false;
            continue;
        }
        index += 1;
        column += 1;
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == b'"' {
            break;
        }
    }
    (index, line, column)
}

fn try_skip_char_literal(
    bytes: &[u8],
    index: usize,
    line: usize,
    column: usize,
) -> Option<(usize, usize, usize)> {
    let &first = bytes.get(index)?;
    let quote_pos = if first == b'\'' {
        index
    } else if first == b'b'
        && bytes.get(index + 1) == Some(&b'\'')
        && !prev_is_ident_continue(bytes, index)
    {
        index + 1
    } else {
        return None;
    };

    let after_quote = quote_pos + 1;
    let &next = bytes.get(after_quote)?;
    if next == b'\\' {
        let mut pos = after_quote + 1;
        if bytes.get(pos).is_some() {
            pos += 1;
        }
        while let Some(&byte) = bytes.get(pos) {
            if byte == b'\n' {
                return None;
            }
            if byte == b'\'' {
                let end = pos + 1;
                return Some((end, line, column + (end - index)));
            }
            pos += 1;
        }
        return None;
    }

    if next == b'\n' || next == b'\'' {
        return None;
    }

    let char_width = utf8_char_width(next);
    let closing = after_quote + char_width;
    if bytes.get(closing) == Some(&b'\'') {
        let end = closing + 1;
        return Some((end, line, column + (end - index)));
    }

    None
}

const fn utf8_char_width(first_byte: u8) -> usize {
    if first_byte < 0x80 {
        1
    } else if (first_byte & 0xE0) == 0xC0 {
        2
    } else if (first_byte & 0xF0) == 0xE0 {
        3
    } else {
        4
    }
}

fn skip_block_comment(
    bytes: &[u8],
    mut index: usize,
    mut line: usize,
    mut column: usize,
) -> (usize, usize, usize) {
    let mut depth = 1usize;
    while let Some(&byte) = bytes.get(index) {
        if byte == b'\n' {
            index += 1;
            line += 1;
            column = 1;
            continue;
        }
        if byte == b'/' && bytes.get(index + 1) == Some(&b'*') {
            depth += 1;
            index += 2;
            column += 2;
            continue;
        }
        if byte == b'*' && bytes.get(index + 1) == Some(&b'/') {
            depth -= 1;
            index += 2;
            column += 2;
            if depth == 0 {
                break;
            }
            continue;
        }
        index += 1;
        column += 1;
    }
    (index, line, column)
}

fn matches_lint_suppression_attribute(bytes: &[u8], hash_index: usize) -> bool {
    let mut pos = skip_ascii_ws(bytes, hash_index + 1);
    if bytes.get(pos) == Some(&b'!') {
        pos = skip_ascii_ws(bytes, pos + 1);
    }
    if bytes.get(pos) != Some(&b'[') {
        return false;
    }
    pos = skip_ascii_ws(bytes, pos + 1);
    if bytes.get(pos..pos + 5) == Some(b"allow".as_slice()) {
        let next = skip_ascii_ws(bytes, pos + 5);
        return bytes.get(next) == Some(&b'(');
    }
    if bytes.get(pos..pos + 6) == Some(b"expect".as_slice()) {
        let next = skip_ascii_ws(bytes, pos + 6);
        return bytes.get(next) == Some(&b'(');
    }
    false
}

fn skip_ascii_ws(bytes: &[u8], mut index: usize) -> usize {
    while let Some(&byte) = bytes.get(index) {
        if byte.is_ascii_whitespace() {
            index += 1;
        } else {
            break;
        }
    }
    index
}

fn prev_non_ws_byte(bytes: &[u8], index: usize) -> Option<u8> {
    let mut pos = index;
    while let Some(prev) = pos.checked_sub(1) {
        let &byte = bytes.get(prev)?;
        if !byte.is_ascii_whitespace() {
            return Some(byte);
        }
        pos = prev;
    }
    None
}

fn next_non_ws_byte(bytes: &[u8], index: usize) -> Option<u8> {
    let pos = skip_ascii_ws(bytes, index);
    bytes.get(pos).copied()
}

fn check_identifier(span: &IdentSpan<'_>, violations: &mut Vec<Violation>) {
    if span.word == b"unsafe" {
        violations.push(Violation {
            path: span.path.to_path_buf(),
            line: span.line,
            column: span.column,
            reason: "unsafe keyword is forbidden",
        });
        return;
    }

    if (span.word == b"unwrap" || span.word == b"expect")
        && prev_non_ws_byte(span.bytes, span.start) == Some(b'.')
        && next_non_ws_byte(span.bytes, span.end) == Some(b'(')
    {
        violations.push(Violation {
            path: span.path.to_path_buf(),
            line: span.line,
            column: span.column,
            reason: "unwrap and expect calls are forbidden",
        });
        return;
    }

    if (span.word == b"panic"
        || span.word == b"todo"
        || span.word == b"unimplemented"
        || span.word == b"dbg")
        && next_non_ws_byte(span.bytes, span.end) == Some(b'!')
    {
        violations.push(Violation {
            path: span.path.to_path_buf(),
            line: span.line,
            column: span.column,
            reason: "panicking and debug macros are forbidden",
        });
    }
}

const fn is_ident_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

const fn is_ident_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
