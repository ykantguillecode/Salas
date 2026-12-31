//! Búsqueda y descarga en el NCBI (E-utilities).
// shortcut: sin limitador de frecuencia; el ritmo lo pone el usuario al pulsar. Añadir un mínimo de 340 ms entre peticiones si se automatiza la búsqueda.

use std::sync::mpsc::channel;

use super::{FetchJob, Hit, SearchJob, Source, encode, get, json, unexpected};

const URL: &str = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils";

fn database(db: Source) -> &'static str {
    match db {
        Source::Protein => "protein",
        _ => "nuccore",
    }
}

/// esearch da los UIDs y esummary sus datos.
pub fn search(db: Source, query: &str, limit: usize) -> SearchJob {
    let (tx, rx) = channel();
    let name = database(db);
    let url = format!(
        "{URL}/esearch.fcgi?db={name}&term={}&retmode=json&retmax={limit}&tool=Salas",
        encode(query)
    );
    std::thread::spawn(move || {
        let hits = get(&url)
            .and_then(|body| parse_esearch(&body))
            .and_then(|ids| {
                if ids.is_empty() {
                    return Ok(Vec::new());
                }
                let url = format!(
                    "{URL}/esummary.fcgi?db={name}&id={}&retmode=json&tool=Salas",
                    ids.join(",")
                );
                parse_esummary(&get(&url)?)
            });
        let _ = tx.send(hits);
    });
    SearchJob {
        rx,
        query: query.to_owned(),
        source: db,
    }
}

pub fn fetch(db: Source, accession: &str) -> FetchJob {
    let (tx, rx) = channel();
    let url = format!(
        "{URL}/efetch.fcgi?db={}&id={}&rettype={}&retmode=text&tool=Salas",
        database(db),
        encode(accession),
        // gbwithparts: un registro CONTIG llegaría sin secuencia con "gb" (solo en nuccore).
        if db == Source::Nucleotide {
            "gbwithparts"
        } else {
            "gp"
        }
    );
    let name = format!("{accession}.gb");
    std::thread::spawn(move || {
        let _ = tx.send(get(&url).map(|text| (name, text)));
    });
    FetchJob {
        rx,
        accession: accession.to_owned(),
    }
}

fn parse_esearch(text: &str) -> Result<Vec<String>, String> {
    let root = json(text)?;
    let ids = root["esearchresult"]["idlist"]
        .as_array()
        .ok_or_else(unexpected)?;
    Ok(ids
        .iter()
        .filter_map(|id| id.as_str())
        .map(str::to_owned)
        .collect())
}

fn parse_esummary(text: &str) -> Result<Vec<Hit>, String> {
    let root = json(text)?;
    let result = &root["result"];
    let uids = result["uids"].as_array().ok_or_else(unexpected)?;
    Ok(uids
        .iter()
        .filter_map(|uid| {
            let entry = &result[uid.as_str()?];
            let accession = entry["accessionversion"]
                .as_str()
                .or_else(|| entry["caption"].as_str())?;
            Some(Hit {
                accession: accession.to_owned(),
                name: entry["title"].as_str().unwrap_or_default().to_owned(),
                description: entry["organism"].as_str().unwrap_or_default().to_owned(),
                length: entry["slen"].as_u64().map(|n| n as usize),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrez_esearch_json_lists_uids() {
        let body = r#"{"header":{},"esearchresult":{"count":"2","idlist":["1401724401","42"]}}"#;
        assert_eq!(parse_esearch(body).unwrap(), ["1401724401", "42"]);
    }

    #[test]
    fn entrez_esummary_json_parses_title_and_length() {
        let body = r#"{"result":{"uids":["1401724401"],"1401724401":{"caption":"NM_000518",
            "title":"Homo sapiens hemoglobin subunit beta (HBB), mRNA","slen":628,
            "organism":"Homo sapiens","accessionversion":"NM_000518.5"}}}"#;
        let hits = parse_esummary(body).unwrap();
        assert_eq!(hits[0].accession, "NM_000518.5");
        assert!(hits[0].name.contains("(HBB)"));
        assert_eq!(hits[0].description, "Homo sapiens");
        assert_eq!(hits[0].length, Some(628));
    }

    #[test]
    fn malformed_json_is_an_error_not_a_panic() {
        assert!(parse_esearch("").is_err());
        assert!(parse_esearch("{}").is_err());
        assert!(parse_esummary("[1,").is_err());
        assert!(parse_esummary(r#"{"error":"x"}"#).is_err());
    }
}
