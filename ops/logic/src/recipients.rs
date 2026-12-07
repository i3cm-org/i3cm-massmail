//! Reading a recipient list (CSV, XLSX/XLS/ODS, JSON) into rows of named fields.

use std::io::Cursor;

use calamine::{Data, Reader, open_workbook_auto_from_rs};

type Result<T> = std::result::Result<T, String>;

macro_rules! bail {
    ($($t:tt)*) => { return Err(format!($($t)*)) };
}

/// One row of a list: column → value.
pub type Row = std::collections::BTreeMap<String, String>;

#[derive(Debug)]
pub struct Table {
    pub columns: Vec<String>,
    /// Rows with their line in the list (the header is line 1; empty rows are left out).
    pub rows: Vec<(usize, Row)>,
}

fn cell_to_string(d: &Data) -> String {
    match d {
        Data::Empty => String::new(),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        other => other.to_string(),
    }
}

fn from_grid(grid: Vec<Vec<String>>) -> Result<Table> {
    let mut it = grid.into_iter();
    let header = it.next().ok_or("the recipient list is empty")?;
    let columns: Vec<String> = header.iter().map(|h| h.trim().to_string()).collect();
    let mut seen = std::collections::HashSet::new();
    for c in columns.iter().filter(|c| !c.is_empty()) {
        if !seen.insert(c) {
            bail!("column `{c}` appears twice in the header");
        }
    }
    let mut rows = Vec::new();
    for (i, cells) in it.enumerate() {
        if cells.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        if cells.len() > columns.len()
            && cells[columns.len()..].iter().any(|c| !c.trim().is_empty())
        {
            bail!("line {}: more cells than columns", i + 2);
        }
        let mut row = Row::new();
        for (j, col) in columns.iter().enumerate() {
            if col.is_empty() {
                continue;
            }
            row.insert(col.clone(), cells.get(j).cloned().unwrap_or_default());
        }
        rows.push((i + 2, row));
    }
    Ok(Table {
        columns: columns.into_iter().filter(|c| !c.is_empty()).collect(),
        rows,
    })
}

/// The format of a list from its file name or media type: `csv`, `xlsx`, `ods` or `json`.
pub fn detect_format(name: &str, media_type: Option<&str>) -> &'static str {
    let lower = name.to_ascii_lowercase();
    let mt = media_type.unwrap_or("").to_ascii_lowercase();
    if lower.ends_with(".xlsx")
        || lower.ends_with(".xls")
        || lower.ends_with(".xlsm")
        || mt.contains("spreadsheetml")
        || mt.contains("ms-excel")
    {
        "xlsx"
    } else if lower.ends_with(".ods") || mt.contains("opendocument.spreadsheet") {
        "ods"
    } else if lower.ends_with(".json") || mt.contains("json") {
        "json"
    } else {
        "csv"
    }
}

/// Read a list. `format` as from [`detect_format`]; `delimiter` for CSV (detected otherwise);
/// `sheet` for spreadsheets (the first otherwise).
pub fn read_table(
    bytes: &[u8],
    format: &str,
    delimiter: Option<char>,
    sheet: Option<&str>,
) -> Result<Table> {
    match format {
        "xlsx" | "xls" | "ods" => {
            let mut wb = open_workbook_auto_from_rs(Cursor::new(bytes.to_vec()))
                .map_err(|e| format!("cannot open the spreadsheet: {e}"))?;
            let name = match sheet {
                Some(s) => s.to_string(),
                None => wb
                    .sheet_names()
                    .first()
                    .cloned()
                    .ok_or("the workbook has no sheet")?,
            };
            let range = wb
                .worksheet_range(&name)
                .map_err(|e| format!("sheet `{name}`: {e}"))?;
            let grid = range
                .rows()
                .map(|r| r.iter().map(cell_to_string).collect())
                .collect();
            from_grid(grid)
        }
        "json" => {
            let v: Vec<serde_json::Map<String, serde_json::Value>> = serde_json::from_slice(bytes)
                .map_err(|e| format!("JSON must be a flat array of objects: {e}"))?;
            let mut columns: Vec<String> = Vec::new();
            for o in &v {
                for k in o.keys() {
                    if !columns.contains(k) {
                        columns.push(k.clone());
                    }
                }
            }
            let rows = v
                .into_iter()
                .enumerate()
                .map(|(i, o)| {
                    let row = o
                        .into_iter()
                        .map(|(k, v)| {
                            let s = match v {
                                serde_json::Value::String(s) => s,
                                serde_json::Value::Null => String::new(),
                                other => other.to_string(),
                            };
                            (k, s)
                        })
                        .collect();
                    (i + 1, row)
                })
                .collect();
            Ok(Table { columns, rows })
        }
        "csv" => {
            let text = match String::from_utf8(bytes.to_vec()) {
                Ok(t) => t,
                // Windows-1252 fallback for Excel exports (Latin-1 range)
                Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
            };
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
            let delim = match delimiter {
                Some(d) if d.is_ascii() => d as u8,
                Some(d) => bail!("CSV delimiter `{d}` is not ASCII"),
                None => {
                    let first = text.lines().next().unwrap_or("");
                    if first.matches(';').count() > first.matches(',').count() {
                        b';'
                    } else if first.matches('\t').count() > first.matches(',').count() {
                        b'\t'
                    } else {
                        b','
                    }
                }
            };
            let mut rdr = csv::ReaderBuilder::new()
                .delimiter(delim)
                .has_headers(false)
                .flexible(true)
                .from_reader(text.as_bytes());
            let mut grid = Vec::new();
            for (i, rec) in rdr.records().enumerate() {
                let rec = rec.map_err(|e| format!("CSV line {}: {e}", i + 1))?;
                grid.push(rec.iter().map(str::to_string).collect());
            }
            from_grid(grid)
        }
        other => bail!("unknown list format `{other}`; use csv, xlsx, ods or json"),
    }
}

/// Whether `s` is an address the module `mail` takes: exactly one `@` with something on both
/// sides, printable ASCII only, none of `<>,;:"()[]\\`.
pub fn address_ok(s: &str) -> bool {
    match s.split_once('@') {
        Some((local, domain)) => {
            !local.is_empty()
                && !domain.is_empty()
                && !domain.contains('@')
                && s.chars()
                    .all(|c| c.is_ascii_graphic() && !"<>,;:\"()[]\\".contains(c))
        }
        None => false,
    }
}

/// Split a cell holding several addresses, separated by `,` or `;`; `Name <address>` becomes the
/// address.
pub fn parse_addresses(cell: &str) -> Result<Vec<String>> {
    let one_line: String = cell
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    one_line
        .split([',', ';'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            let a = match (s.rfind('<'), s.ends_with('>')) {
                (Some(i), true) => s[i + 1..s.len() - 1].trim(),
                _ => s,
            };
            if address_ok(a) {
                Ok(a.to_string())
            } else {
                Err(format!("invalid address `{s}`"))
            }
        })
        .collect()
}

/// Addresses of a row from its columns plus fixed ones.
pub fn addresses(
    row: &Row,
    columns: &[String],
    fixed: &[String],
    what: &str,
) -> Result<Vec<String>> {
    let mut out = Vec::new();
    for c in columns {
        let v = row
            .get(c)
            .ok_or_else(|| format!("{what} column `{c}` is not in the recipient list"))?;
        out.extend(parse_addresses(v)?);
    }
    for f in fixed {
        out.extend(parse_addresses(f)?);
    }
    Ok(out)
}

/// Every address once, in the order of first appearance (To, Cc, Bcc).
pub fn rcpt(lists: &[&[String]]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for a in lists.iter().flat_map(|l| l.iter()) {
        if !out.iter().any(|x| x.eq_ignore_ascii_case(a)) {
            out.push(a.clone());
        }
    }
    out
}

/// `nein`, `no`, `false` or `0` in the skip column leaves a row out.
pub fn is_skip_value(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "nein" | "no" | "false" | "0"
    )
}

/// One value of a list as it is kept: line breaks stay (`\r\n` and `\r` become `\n`), tabs become
/// spaces, other control characters are removed, and the value is trimmed. Address columns are
/// made one line before they are checked ([`parse_addresses`]); a subject or header with a line
/// break fails its row.
pub fn sanitize_value(v: &str) -> String {
    let v = v.replace("\r\n", "\n").replace('\r', "\n");
    let v: String = v
        .chars()
        .filter_map(|c| match c {
            '\n' => Some('\n'),
            '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    v.trim().to_string()
}

/// Every value of a row through [`sanitize_value`].
pub fn sanitize(row: &Row) -> Row {
    row.iter()
        .map(|(k, v)| (k.clone(), sanitize_value(v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_with_semicolons_bom_and_empty_rows() {
        let t = read_table(
            "\u{feff}Name;Mail\nAnn;a@x.example\n;\nBob;\"b@x.example; c@x.example\"\n".as_bytes(),
            "csv",
            None,
            None,
        )
        .unwrap();
        assert_eq!(t.columns, vec!["Name", "Mail"]);
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.rows[1].0, 4);
        let a = addresses(&t.rows[1].1, &["Mail".into()], &[], "to").unwrap();
        assert_eq!(a.len(), 2);
    }

    #[test]
    fn several_addresses_in_one_cell() {
        let a = parse_addresses("a@x.example; B <b@x.example>, c@x.example").unwrap();
        assert_eq!(a, vec!["a@x.example", "b@x.example", "c@x.example"]);
        assert!(parse_addresses("not an address").is_err());
        assert!(parse_addresses("a@b@x.example").is_err());
        assert!(parse_addresses("Ann <a(x)@x.example>").is_err());
        assert!(parse_addresses("ä@x.example").is_err());
        assert_eq!(rcpt(&[&a, &["A@x.example".into()]]), a);
    }

    #[test]
    fn json_and_duplicates() {
        let t = read_table(br#"[{"Name":"A","N":1},{"Name":null}]"#, "json", None, None).unwrap();
        assert_eq!(t.rows[0].1["N"], "1");
        assert_eq!(t.rows[1].1["Name"], "");
        assert!(read_table(b"A,A\n1,2\n", "csv", None, None).is_err());
    }

    #[test]
    fn sanitize_keeps_line_breaks() {
        assert_eq!(
            sanitize_value("  Line 1\r\nLine 2\rLine 3\n\tend\u{7} "),
            "Line 1\nLine 2\nLine 3\n end"
        );
        // an address cell is one line before it is checked
        assert_eq!(
            parse_addresses("Ann\n<a@x.example>;\nb@x.example").unwrap(),
            vec!["a@x.example", "b@x.example"]
        );
    }

    #[test]
    fn too_many_cells() {
        assert!(read_table(b"A\n1,2\n", "csv", None, None).is_err());
    }

    #[test]
    fn detect() {
        assert_eq!(detect_format("x.XLSX", None), "xlsx");
        assert_eq!(detect_format("list", Some("application/json")), "json");
        assert_eq!(detect_format("a.csv", None), "csv");
    }
}
