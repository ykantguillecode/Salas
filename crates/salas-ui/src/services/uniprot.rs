//! Búsqueda y descarga en UniProtKB (API REST).

use std::sync::mpsc::channel;

use serde_json::Value;

use super::{FetchJob, Hit, SearchJob, Source, encode, get, json, unexpected};

const URL: &str = "https://rest.uniprot.org/uniprotkb";

pub fn search(query: &str, limit: usize) -> SearchJob {
    let (tx, rx) = channel();
    let url = format!(
        "{URL}/search?query={}&format=json&size={limit}&fields=accession,id,protein_name,organism_name,length",
        encode(query)
    );
    std::thread::spawn(move || {
        let _ = tx.send(get(&url).and_then(|body| parse_search(&body)));
    });
    SearchJob {
        rx,
        query: query.to_owned(),
        source: Source::UniProt,
    }
}

/// Descarga en formato texto (Swiss-Prot).
pub fn fetch(accession: &str) -> FetchJob {
    let (tx, rx) = channel();
    let url = format!("{URL}/{}.txt", encode(accession));
    let name = format!("{accession}.txt");
    std::thread::spawn(move || {
        let _ = tx.send(get(&url).map(|text| (name, text)));
    });
    FetchJob {
        rx,
        accession: accession.to_owned(),
    }
}

fn parse_search(text: &str) -> Result<Vec<Hit>, String> {
    let root = json(text)?;
    let results = root["results"].as_array().ok_or_else(unexpected)?;
    Ok(results
        .iter()
        .filter_map(|entry| {
            let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
            let protein = &entry["proteinDescription"];
            // TrEMBL no tiene nombre recomendado, solo el enviado por los autores.
            let full = protein["recommendedName"]["fullName"]["value"]
                .as_str()
                .or_else(|| protein["submissionNames"][0]["fullName"]["value"].as_str());
            let organism = entry["organism"]["scientificName"].as_str();
            Some(Hit {
                accession: entry["primaryAccession"].as_str()?.to_owned(),
                name: text(&entry["uniProtkbId"]),
                description: [organism, full]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" · "),
                length: entry["sequence"]["length"].as_u64().map(|n| n as usize),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniprot_search_json_parses_accession_and_organism() {
        let body = r#"{"results":[{"primaryAccession":"P69905","uniProtkbId":"HBA_HUMAN",
            "organism":{"scientificName":"Homo sapiens"},
            "proteinDescription":{"recommendedName":{"fullName":{"value":"Hemoglobin subunit alpha"}}},
            "sequence":{"length":142}},
            {"primaryAccession":"A0A000","proteinDescription":{"submissionNames":[{"fullName":{"value":"Unnamed"}}]}}]}"#;
        let hits = parse_search(body).unwrap();
        assert_eq!(hits[0].accession, "P69905");
        assert_eq!(hits[0].name, "HBA_HUMAN");
        assert_eq!(
            hits[0].description,
            "Homo sapiens · Hemoglobin subunit alpha"
        );
        assert_eq!(hits[0].length, Some(142));
        assert_eq!(hits[1].description, "Unnamed");
    }

    #[test]
    fn uniprot_search_json_without_results_is_empty() {
        assert!(parse_search(r#"{"results":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn malformed_json_is_an_error_not_a_panic() {
        assert!(parse_search("<html>").is_err());
        assert!(parse_search(r#"{"messages":["bad query"]}"#).is_err());
    }
}
