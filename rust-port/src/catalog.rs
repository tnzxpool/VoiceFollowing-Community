//! Read and validate StemBatch's local catalog without media access.
use crate::text::validate_text;
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

pub const FIELDS: [&str; 12] = [
    "position",
    "batch",
    "video_id",
    "video_title",
    "video_url",
    "title",
    "artist",
    "reviewed",
    "download_ok",
    "lyrics_url",
    "lyrics_search_url",
    "lyrics_file",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogRow {
    pub position: usize,
    pub batch: usize,
    pub video_id: String,
    pub artist: String,
    pub title: String,
    pub video_url: String,
    pub fields: BTreeMap<String, String>,
}

fn positive(value: &str, name: &str) -> Result<usize, String> {
    let number: isize = value
        .trim()
        .parse()
        .map_err(|_| format!("{name} non valido: {value:?}"))?;
    usize::try_from(number)
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("{name} deve essere positivo: {value:?}"))
}

pub fn parse_catalog(raw: &[u8]) -> Result<Vec<CatalogRow>, String> {
    if raw.len() > 10 * 1024 * 1024 {
        return Err("catalog.csv troppo grande".into());
    }
    let raw = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    let mut reader = csv::ReaderBuilder::new().flexible(true).from_reader(raw);
    let header = reader.headers().map_err(|error| error.to_string())?.clone();
    let required = &FIELDS;
    if !required
        .iter()
        .all(|name| header.iter().any(|h| h == *name))
    {
        return Err("Colonne mancanti in catalog.csv".into());
    }
    let mut rows = Vec::new();
    let mut ids = HashSet::new();
    for record in reader.records() {
        let record = record.map_err(|error| error.to_string())?;
        if rows.len() >= 5000 {
            return Err("catalog.csv contiene troppe righe".into());
        }
        let mut fields = BTreeMap::new();
        for name in required {
            let index = header.iter().position(|h| h == *name).unwrap();
            let value = record
                .get(index)
                .ok_or_else(|| format!("Campo mancante: {name}"))?;
            validate_text(value, if name.ends_with("url") { 2048 } else { 500 }, false)
                .map_err(|_| format!("{name}: testo non valido"))?;
            fields.insert((*name).to_owned(), value.to_owned());
        }
        let position = positive(&fields["position"], "position")?;
        let batch = positive(&fields["batch"], "batch")?;
        let video_id = fields["video_id"].clone();
        if !video_id.is_empty() && !ids.insert(video_id.clone()) {
            return Err("ID video duplicati in catalog.csv".into());
        }
        rows.push(CatalogRow {
            position,
            batch,
            video_id,
            artist: fields["artist"].clone(),
            title: fields["title"].clone(),
            video_url: fields["video_url"].clone(),
            fields,
        });
    }
    Ok(rows)
}

pub fn read_catalog(root: &Path) -> Result<Vec<CatalogRow>, String> {
    let root = root.canonicalize().map_err(|error| error.to_string())?;
    let path = root
        .join("catalog.csv")
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !path.starts_with(&root) {
        return Err("catalog.csv fuori dal progetto".into());
    }
    let metadata = std::fs::metadata(&path).map_err(|error| error.to_string())?;
    if metadata.len() > 10 * 1024 * 1024 {
        return Err("catalog.csv troppo grande".into());
    }
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    parse_catalog(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_fields_bom_and_duplicate_ids() {
        let header = FIELDS.join(",");
        let row =
            "1,1,AbCdEf12345,\"Video, live\",https://youtu.be/AbCdEf12345,Song,Artist,yes,no,,,,";
        let csv = format!("\u{feff}{header}\r\n{row}\r\n");
        let parsed = parse_catalog(csv.as_bytes()).unwrap();
        assert_eq!(parsed[0].fields["video_title"], "Video, live");
        assert!(parse_catalog(format!("{csv}{row}\n").as_bytes()).is_err());
    }
}
