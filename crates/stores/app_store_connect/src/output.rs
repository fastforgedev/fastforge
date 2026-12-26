use anyhow::{Result, anyhow};
use serde::Serialize;
use serde_json::{Map, Value};
use std::io::IsTerminal;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use unicode_width::UnicodeWidthStr;

static VERBOSITY: AtomicU8 = AtomicU8::new(0);
static NO_COLOR: AtomicBool = AtomicBool::new(false);

pub fn configure_output(verbose: bool, debug: bool, no_color: bool) {
    let level = if debug {
        2
    } else if verbose {
        1
    } else {
        0
    };
    VERBOSITY.store(level, Ordering::Relaxed);
    NO_COLOR.store(no_color, Ordering::Relaxed);
}

pub fn is_verbose() -> bool {
    VERBOSITY.load(Ordering::Relaxed) >= 1
}

pub fn is_debug() -> bool {
    VERBOSITY.load(Ordering::Relaxed) >= 2
}

pub fn is_no_color() -> bool {
    NO_COLOR.load(Ordering::Relaxed)
}

pub fn log_verbose(message: &str) {
    if is_verbose() {
        eprintln!("[verbose] {message}");
    }
}

pub fn log_debug(message: &str) {
    if is_debug() {
        eprintln!("[debug] {message}");
    }
}

fn use_color() -> bool {
    !is_no_color() && std::env::var_os("NO_COLOR").is_none() && std::io::stdout().is_terminal()
}

pub fn print_json<T: Serialize>(value: &T, fields: Option<&str>) -> Result<()> {
    let value = serde_json::to_value(value)?;
    let value = select_fields(value, fields)?;
    println!("{}", serde_json::to_string_pretty(&value)?);
    Ok(())
}

pub fn select_fields(value: Value, fields: Option<&str>) -> Result<Value> {
    let Some(fields) = fields else {
        return Ok(value);
    };
    let fields: Vec<&str> = fields
        .split(',')
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .collect();
    if fields.is_empty() {
        return Ok(value);
    }

    match value {
        Value::Array(items) => items
            .into_iter()
            .map(|item| select_object_fields(item, &fields))
            .collect::<Result<Vec<_>>>()
            .map(Value::Array),
        item => select_object_fields(item, &fields),
    }
}

fn select_object_fields(value: Value, fields: &[&str]) -> Result<Value> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("--json field selection requires object output"))?;
    let mut selected = Map::new();
    for field in fields {
        let value = object.get(*field).ok_or_else(|| {
            let available = object.keys().cloned().collect::<Vec<_>>().join(", ");
            anyhow!("unknown JSON field `{field}`; available fields: {available}")
        })?;
        selected.insert((*field).to_string(), value.clone());
    }
    Ok(Value::Object(selected))
}

pub fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    print!("{}", render_table(headers, rows, use_color()));
}

pub fn render_table(headers: &[&str], rows: &[Vec<String>], color: bool) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|header| header.width()).collect();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            if let Some(width) = widths.get_mut(index) {
                *width = (*width).max(cell.width());
            }
        }
    }

    let mut out = String::new();
    write_row(
        &mut out,
        &headers
            .iter()
            .map(|value| (*value).to_string())
            .collect::<Vec<_>>(),
        &widths,
        color,
    );
    for row in rows {
        write_row(&mut out, row, &widths, false);
    }
    out
}

fn write_row(out: &mut String, row: &[String], widths: &[usize], bold: bool) {
    for (index, cell) in row.iter().enumerate() {
        let width = widths.get(index).copied().unwrap_or(cell.width());
        let formatted = if bold {
            format!("\x1b[1m{cell}\x1b[0m")
        } else {
            cell.clone()
        };
        if index + 1 == row.len() {
            out.push_str(&formatted);
        } else {
            let visual_width = cell.width();
            let padding = width.saturating_sub(visual_width);
            out.push_str(&formatted);
            out.push_str(&" ".repeat(padding + 2));
        }
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_table_respects_color_toggle() {
        let rows = vec![vec!["1".into(), "Demo".into()]];
        let colored = render_table(&["ID", "NAME"], &rows, true);
        let plain = render_table(&["ID", "NAME"], &rows, false);

        assert!(colored.contains("\x1b[1mID\x1b[0m"));
        assert!(!plain.contains("\x1b["));
        assert!(plain.contains("ID  NAME\n1   Demo\n"));
    }

    #[test]
    fn configure_output_updates_verbosity_and_color_flags() {
        configure_output(true, false, true);
        assert!(is_verbose());
        assert!(!is_debug());
        assert!(is_no_color());

        configure_output(false, true, false);
        assert!(is_verbose());
        assert!(is_debug());
        assert!(!is_no_color());

        configure_output(false, false, false);
        assert!(!is_verbose());
        assert!(!is_debug());
        assert!(!is_no_color());
    }
}
