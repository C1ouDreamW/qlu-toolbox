use crate::{
    diagnostics::{write_error, Channel, ErrorCode, Operation, Outcome, Stage},
    storage::atomic_write,
};
use calamine::{Data, DataRef, ExcelDateTime, Reader, Xls, Xlsx};
use serde::Serialize;
use std::{
    fs,
    io::{self, Cursor, Read},
    path::Path,
    time::Instant,
};
use zip::ZipArchive;

pub const MAX_WORKBOOK_BYTES: usize = 20 * 1024 * 1024;
const MAX_BACKUP_BYTES: usize = 2 * 1024 * 1024;
const MAX_XML_BYTES: usize = 50 * 1024 * 1024;
const MAX_ROWS: usize = 20_000;
const MAX_COLUMNS: usize = 256;
const XLS_MAGIC: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
const XLSX_MAGIC: &[u8] = b"PK\x03\x04";

#[derive(Debug, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub enum ScheduleSource {
    Workbook {
        file_name: String,
        rows: Vec<Vec<String>>,
    },
    Backup {
        file_name: String,
        payload: String,
    },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeRows {
    file_name: String,
    file_path: String,
    rows: Vec<Vec<String>>,
}

pub fn read_schedule_file(path: &Path) -> io::Result<ScheduleSource> {
    read_schedule_bytes(file_name(path)?, &read_file(path, MAX_WORKBOOK_BYTES)?)
}

pub fn read_schedule_bytes(file_name: String, bytes: &[u8]) -> io::Result<ScheduleSource> {
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    if text.iter().find(|byte| !byte.is_ascii_whitespace()) == Some(&b'{') {
        if bytes.len() > MAX_BACKUP_BYTES {
            return Err(invalid("课表备份超过 2 MB 限制"));
        }
        let payload = std::str::from_utf8(text).map_err(|_| invalid("课表备份编码无效"))?;
        return Ok(ScheduleSource::Backup {
            file_name,
            payload: payload.into(),
        });
    }
    Ok(ScheduleSource::Workbook {
        file_name,
        rows: workbook_rows(bytes)?,
    })
}

pub fn read_grade_file(path: &Path) -> io::Result<GradeRows> {
    let bytes = read_file(path, MAX_WORKBOOK_BYTES)?;
    if !bytes.starts_with(XLSX_MAGIC) {
        return Err(invalid("请选择 XLSX 成绩文件"));
    }
    Ok(GradeRows {
        file_name: file_name(path)?,
        file_path: path.to_string_lossy().into_owned(),
        rows: workbook_rows(&bytes)?,
    })
}

pub fn export_extension(bytes: &[u8]) -> io::Result<&'static str> {
    if bytes.starts_with(XLSX_MAGIC) {
        Ok("xlsx")
    } else if bytes.starts_with(XLS_MAGIC) {
        Ok("xls")
    } else {
        Err(invalid("导出内容不是有效的 Excel 文件"))
    }
}

#[derive(Debug)]
pub enum GradeExportError {
    SemesterMismatch,
    Workbook(io::Error),
    Save(io::Error),
}

impl GradeExportError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::SemesterMismatch | Self::Workbook(_) => ErrorCode::InvalidData,
            Self::Save(error) => write_error(error),
        }
    }
}

impl std::fmt::Display for GradeExportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::SemesterMismatch => f.write_str("成绩文件的学期与所选学期不一致，已拒绝保存"),
            Self::Workbook(error) | Self::Save(error) => error.fmt(f),
        }
    }
}

impl From<io::Error> for GradeExportError {
    fn from(error: io::Error) -> Self {
        Self::Workbook(error)
    }
}

pub fn save_grade_export(
    path: &Path,
    bytes: &[u8],
    wanted: u8,
    retry_mismatch: bool,
    diagnostics: Option<(&Operation, Channel)>,
) -> Result<(), GradeExportError> {
    let started = Instant::now();
    let validation = (|| {
        if path.extension().and_then(|extension| extension.to_str()) != Some(export_extension(bytes)?) {
            return Err(invalid("成绩文件扩展名与导出内容不匹配").into());
        }
        validate_grade_period(&workbook_rows(bytes)?, wanted)
    })();
    if let Some((op, channel)) = diagnostics {
        let outcome = match validation {
            Ok(()) => Outcome::Succeeded,
            Err(GradeExportError::SemesterMismatch) if retry_mismatch => Outcome::Retry,
            Err(_) => Outcome::Failed,
        };
        op.event(Stage::Parse, outcome, channel, validation.as_ref().err().map(GradeExportError::code), None, Some(started));
    }
    validation?;
    let started = Instant::now();
    let saved = atomic_write(path, bytes);
    if let Some((op, channel)) = diagnostics {
        let outcome = if saved.is_ok() { Outcome::Succeeded } else { Outcome::Failed };
        op.event(Stage::Save, outcome, channel, saved.as_ref().err().map(write_error), None, Some(started));
    }
    saved.map_err(GradeExportError::Save)
}

fn validate_grade_period(rows: &[Vec<String>], wanted: u8) -> Result<(), GradeExportError> {
    let Some((header, course, period)) =
        rows.iter().take(12).enumerate().find_map(|(index, row)| {
            let course = row
                .iter()
                .position(|cell| matches!(cell.as_str(), "课程名称" | "课程名"))?;
            let period = row
                .iter()
                .position(|cell| matches!(cell.as_str(), "学期" | "学期名称"))?;
            Some((index, course, period))
        })
    else {
        return Err(invalid("导出的 Excel 缺少成绩表头").into());
    };
    let mut found = false;
    for row in &rows[header + 1..] {
        if !row.get(course).is_some_and(|cell| !cell.is_empty()) {
            continue;
        }
        found = true;
        let actual = row.get(period).map(String::as_str);
        let matches = match wanted {
            1 => matches!(actual, Some("1" | "3" | "一" | "第一学期" | "第1学期")),
            2 => matches!(actual, Some("2" | "12" | "二" | "第二学期" | "第2学期")),
            _ => false,
        };
        if !matches {
            return Err(GradeExportError::SemesterMismatch);
        }
    }
    if !found {
        return Err(invalid("所选学期暂无成绩，请确认所选时间").into());
    }
    Ok(())
}

fn file_name(path: &Path) -> io::Result<String> {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| invalid("文件名称无效"))
}

fn read_file(path: &Path, maximum: usize) -> io::Result<Vec<u8>> {
    let metadata = fs::metadata(path)
        .map_err(|error| io::Error::new(error.kind(), "所选文件不存在或无法读取"))?;
    if !metadata.is_file() {
        return Err(invalid("请选择普通文件"));
    }
    if metadata.len() > maximum as u64 {
        return Err(invalid("文件超过 20 MB 限制"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(maximum as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > maximum {
        return Err(invalid("文件超过 20 MB 限制"));
    }
    Ok(bytes)
}

fn workbook_rows(bytes: &[u8]) -> io::Result<Vec<Vec<String>>> {
    if bytes.len() > MAX_WORKBOOK_BYTES {
        return Err(invalid("Excel 文件超过 20 MB 限制"));
    }
    if bytes.starts_with(XLSX_MAGIC) {
        xlsx_rows(bytes)
    } else if bytes.starts_with(XLS_MAGIC) {
        xls_rows(bytes)
    } else {
        Err(invalid(
            "无法识别文件格式，请选择 .xls、.xlsx 或课表备份 JSON",
        ))
    }
}

fn xls_rows(bytes: &[u8]) -> io::Result<Vec<Vec<String>>> {
    let unreadable = |_| invalid("无法读取该 XLS 文件");
    let mut workbook = Xls::new(Cursor::new(bytes)).map_err(unreadable)?;
    let sheet = workbook
        .worksheet_range_at(0)
        .ok_or_else(|| invalid("Excel 中没有工作表"))?
        .map_err(unreadable)?;
    let Some((last_row, last_col)) = sheet.end() else {
        return Ok(Vec::new());
    };
    ensure_cell_in_bounds(last_row, last_col)?;
    let first_col = sheet.start().expect("非空工作表的起点").1 as usize;
    let mut rows = Vec::new();
    for row in sheet.rows() {
        let mut values = vec![String::new(); first_col];
        values.extend(row.iter().map(|cell| match cell {
            Data::DateTime(date) => format_xls_date(date),
            Data::Bool(value) => u8::from(*value).to_string(),
            Data::Error(_) | Data::Empty => String::new(),
            cell => cell.to_string().trim().into(),
        }));
        if values.iter().any(|word| !word.is_empty()) {
            rows.push(values);
        }
    }
    Ok(rows)
}

fn format_xls_date(date: &ExcelDateTime) -> String {
    let Some(value) = date.as_datetime() else {
        return date.as_f64().to_string();
    };
    if value.time() == chrono::NaiveTime::MIN {
        value.format("%Y-%m-%d").to_string()
    } else {
        value.format("%H:%M").to_string()
    }
}

fn xlsx_rows(bytes: &[u8]) -> io::Result<Vec<Vec<String>>> {
    // 保留旧读取器的解压上限，并在构造稠密行之前验证坐标。
    let malformed = || invalid("无法读取该 XLSX 文件，请重新导出后再试");
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| malformed())?;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|_| malformed())?;
        if entry.size() > MAX_XML_BYTES as u64 {
            return Err(invalid("Excel 工作表过大，无法安全读取"));
        }
    }
    let mut workbook = Xlsx::new(Cursor::new(bytes)).map_err(|_| malformed())?;
    let first = workbook
        .sheet_names()
        .into_iter()
        .next()
        .ok_or_else(|| invalid("Excel 中没有工作表"))?;
    let mut sheet = workbook
        .worksheet_cells_reader(&first)
        .map_err(|_| malformed())?;
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut decoded_bytes = 0;
    while let Some(cell) = sheet.next_cell().map_err(|_| malformed())? {
        let (row, col) = cell.get_position();
        ensure_cell_in_bounds(row, col)?;
        let value = match cell.get_value() {
            DataRef::Empty => continue,
            // 旧 XLSX 读取器保留样式为日期的数字序列值。
            DataRef::DateTime(value) => value.as_f64().to_string(),
            DataRef::Bool(value) => u8::from(*value).to_string(),
            DataRef::String(value) | DataRef::DateTimeIso(value) | DataRef::DurationIso(value) => {
                value.trim().into()
            }
            DataRef::SharedString(value) => value.trim().into(),
            DataRef::Int(value) => value.to_string(),
            DataRef::Float(value) => value.to_string(),
            DataRef::Error(value) => value.to_string(),
        };
        decoded_bytes += value.len();
        if decoded_bytes > MAX_XML_BYTES {
            return Err(invalid("Excel 文本过大，无法安全读取"));
        }
        let (row, col) = (row as usize, col as usize);
        if rows.len() <= row {
            rows.resize_with(row + 1, Vec::new);
        }
        if rows[row].len() <= col {
            rows[row].resize_with(col + 1, String::new);
        }
        rows[row][col] = value;
    }
    rows.retain(|row| !row.is_empty());
    Ok(rows)
}

fn ensure_cell_in_bounds(row: u32, col: u32) -> io::Result<()> {
    if row as usize >= MAX_ROWS || col as usize >= MAX_COLUMNS {
        Err(invalid("Excel 行列数超过 20,000 行 / 256 列限制"))
    } else {
        Ok(())
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::TempDir;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn xlsx(cell: &str) -> Vec<u8> {
        xlsx_sheet(&format!(
            r#"<row><c r="{cell}" t="inlineStr"><is><t> 合成课程 </t></is></c></row>"#
        ))
    }

    fn xlsx_sheet(rows: &str) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let parts = [
            ("_rels/.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
              <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
              </Relationships>"#.into()),
            ("xl/workbook.xml", r#"<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"
              xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
              <sheets><sheet name="测试" sheetId="1" r:id="rId1"/></sheets></workbook>"#.into()),
            ("xl/_rels/workbook.xml.rels", r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
              <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet"
              Target="worksheets/sheet1.xml"/></Relationships>"#.into()),
            ("xl/worksheets/sheet1.xml", format!(r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
              <sheetData>{rows}</sheetData></worksheet>"#)),
        ];
        for (name, content) in parts {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn biff_record(stream: &mut Vec<u8>, kind: u16, value: &[u8]) {
        stream.extend(kind.to_le_bytes());
        stream.extend((value.len() as u16).to_le_bytes());
        stream.extend(value);
    }

    fn xls() -> Vec<u8> {
        let mut stream = Vec::new();
        biff_record(&mut stream, 0x0809, &[0, 6, 5, 0]);
        biff_record(&mut stream, 0x00e0, &[0, 0, 14, 0]); // 内置日期格式
        let position = stream.len() + 4;
        biff_record(&mut stream, 0x0085, &[0, 0, 0, 0, 0, 0, 1, 0, b'S']);
        biff_record(&mut stream, 0x000a, &[]);
        let offset = stream.len() as u32;
        stream[position..position + 4].copy_from_slice(&offset.to_le_bytes());
        biff_record(&mut stream, 0x0809, &[0, 6, 0x10, 0]);
        for (column, style, value) in [(0u16, 9u16, 2.0f64), (1, 0, 0.5)] {
            let mut cell = vec![0, 0];
            cell.extend(column.to_le_bytes());
            cell.extend(style.to_le_bytes());
            cell.extend(value.to_le_bytes());
            biff_record(&mut stream, 0x0203, &cell);
        }
        biff_record(&mut stream, 0x000a, &[]);
        let mut container = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        container
            .create_stream("Workbook")
            .unwrap()
            .write_all(&stream)
            .unwrap();
        container.into_inner().into_inner()
    }

    #[test]
    fn reads_synthetic_xls_numbers_and_times() {
        assert_eq!(workbook_rows(&xls()).unwrap(), vec![vec!["2", "12:00"]]);
    }

    #[test]
    fn reads_synthetic_xlsx_with_leading_empty_columns_and_checks_limits() {
        assert_eq!(
            workbook_rows(&xlsx("B1")).unwrap(),
            vec![vec!["", "合成课程"]]
        );
        assert!(workbook_rows(&xlsx("IW1")).is_err());
        assert!(workbook_rows(&xlsx("A20001")).is_err());
        assert!(workbook_rows(b"PK\x03\x04broken").is_err());
    }

    #[test]
    fn reads_backup_and_rejects_oversize_files_before_parsing() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("schedule.json");
        fs::write(&path, b"\xef\xbb\xbf {\"schemaVersion\":1,\"courses\":[]}").unwrap();
        assert!(
            matches!(read_schedule_file(&path).unwrap(), ScheduleSource::Backup { payload, .. } if payload.starts_with(" {"))
        );
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len((MAX_BACKUP_BYTES + 1) as u64)
            .unwrap();
        assert!(read_schedule_file(&path).is_err());
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len((MAX_WORKBOOK_BYTES + 1) as u64)
            .unwrap();
        assert!(read_schedule_file(&path).is_err());
    }

    #[test]
    fn grade_export_checks_contents_before_replacing_file() {
        let root = TempDir::new().unwrap();
        let path = root.path().join("grade.xlsx");
        let header = r#"<row><c r="A1" t="inlineStr"><is><t>课程名称</t></is></c><c r="B1" t="inlineStr"><is><t>学期</t></is></c></row>"#;
        let grade = r#"<row><c r="A2" t="inlineStr"><is><t>合成课程</t></is></c><c r="B2"><v>2</v></c></row>"#;
        let bytes = xlsx_sheet(&format!("{header}{grade}"));
        save_grade_export(&path, &bytes, 2, false, None).unwrap();
        assert_eq!(
            read_grade_file(&path).unwrap().rows[1],
            vec!["合成课程", "2"]
        );
        assert!(save_grade_export(&path, &xlsx_sheet(header), 2, false, None).is_err());
        assert!(matches!(
            save_grade_export(&path, &bytes, 1, false, None),
            Err(GradeExportError::SemesterMismatch)
        ));
        assert!(save_grade_export(&path, b"PK\x03\x04broken", 2, false, None).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
