//! Modelos de AlphaFold DB (API pública de EMBL-EBI).

use std::sync::mpsc::{Receiver, channel};

use serde_json::Value;

use super::{call, contact_error, encode, get, json, read_body, unexpected};

const URL: &str = "https://alphafold.ebi.ac.uk/api";
/// Solo se descargan modelos del propio servicio, diga lo que diga la respuesta.
const FILES: &str = "https://alphafold.ebi.ac.uk/files/";

pub const ATTRIBUTION: &str = "AlphaFold DB (EMBL-EBI / Google DeepMind), CC BY 4.0";

pub struct PredictionJob {
    pub rx: Receiver<Result<Found, String>>,
    pub label: String,
}

impl PredictionJob {
    pub(super) fn spawn(
        label: String,
        work: impl FnOnce() -> Result<Found, String> + Send + 'static,
    ) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(work());
        });
        Self { rx, label }
    }
}

pub struct Found {
    /// Vacía si el modelo no viene de una entrada de UniProt.
    pub accession: String,
    /// mmCIF o PDB tal cual lo sirve la API.
    pub text: String,
    pub name: String,
    pub plddt_mean: Option<f32>,
    /// Cita que exige la licencia de la fuente.
    pub attribution: Option<&'static str>,
}

impl Found {
    /// Rótulo de la fuente para la cabecera del visor.
    pub fn label(&self) -> String {
        if self.attribution.is_some() {
            format!("AlphaFold DB — {}", self.accession)
        } else {
            "ESMFold (NVIDIA NIM)".to_owned()
        }
    }
}

struct Entry {
    accession: String,
    name: String,
    url: String,
    plddt: Option<f32>,
}

pub fn by_accession(accession: &str) -> PredictionJob {
    let accession = accession.trim().to_ascii_uppercase();
    PredictionJob::spawn(accession.clone(), move || {
        let body = api(
            &format!("{URL}/prediction/{}", encode(&accession)),
            tr!(
                "AlphaFold DB has no model for this accession.",
                "AlphaFold DB no tiene ningún modelo para esta accesión."
            ),
        )?;
        download(parse_prediction(&body, &accession)?)
    })
}

/// Solo coincidencias exactas de la secuencia con un monómero.
pub fn by_sequence(sequence: &str) -> PredictionJob {
    let sequence = protein(sequence);
    let residues = sequence.len();
    let label = trf!(
        "a sequence of {residues} aa",
        "una secuencia de {residues} aa"
    );
    PredictionJob::spawn(label, move || {
        let none = tr!(
            "AlphaFold DB has no model with exactly this sequence.",
            "AlphaFold DB no tiene ningún modelo con exactamente esta secuencia."
        );
        let body = api(
            &format!(
                "{URL}/sequence/summary?id={}&type=sequence",
                encode(&sequence)
            ),
            none,
        )?;
        let best = parse_summary(&body)?.into_iter().max_by(|a, b| {
            a.plddt
                .partial_cmp(&b.plddt)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        download(best.ok_or(none)?)
    })
}

/// La secuencia tal como se envía: mayúsculas y sin el `*` final.
pub(super) fn protein(sequence: &str) -> String {
    sequence.trim().trim_end_matches('*').to_ascii_uppercase()
}

fn api(url: &str, not_found: &str) -> Result<String, String> {
    match call(url).map_err(|e| *e) {
        Ok(response) => read_body(response),
        Err(ureq::Error::Status(404, _)) => Err(not_found.to_owned()),
        Err(ureq::Error::Status(code, response)) => {
            Err(http_error(code, &read_body(response).unwrap_or_default()))
        }
        Err(e) => Err(contact_error(&e)),
    }
}

/// Mensaje para una respuesta HTTP de error, con el detalle que dé el servidor.
pub(super) fn http_error(code: u16, body: &str) -> String {
    let value = json(body).unwrap_or(Value::Null);
    let detail: String = ["error", "message", "detail", "title"]
        .iter()
        .find_map(|key| value[*key].as_str())
        .unwrap_or_default()
        .chars()
        .take(200)
        .collect();
    trf!(
        "the server answered with error {code}. {detail}",
        "el servidor respondió con el error {code}. {detail}"
    )
    .trim_end()
    .to_owned()
}

fn download(entry: Entry) -> Result<Found, String> {
    if !entry.url.starts_with(FILES) {
        return Err(unexpected());
    }
    Ok(Found {
        text: get(&entry.url)?,
        accession: entry.accession,
        name: entry.name,
        plddt_mean: entry.plddt,
        attribution: Some(ATTRIBUTION),
    })
}

fn parse_prediction(text: &str, accession: &str) -> Result<Entry, String> {
    let root = json(text)?;
    let list = root.as_array().ok_or_else(unexpected)?;
    // La lista puede traer isoformas; manda la accesión pedida.
    let entry = list
        .iter()
        .find(|e| e["uniprotAccession"].as_str() == Some(accession))
        .or_else(|| list.first())
        .ok_or_else(unexpected)?;
    let url = entry["cifUrl"].as_str().ok_or_else(unexpected)?;
    let accession = entry["uniprotAccession"].as_str().unwrap_or(accession);
    Ok(Entry {
        accession: accession.to_owned(),
        name: entry["modelEntityId"]
            .as_str()
            .unwrap_or(accession)
            .to_owned(),
        url: url.to_owned(),
        plddt: entry["globalMetricValue"].as_f64().map(|v| v as f32),
    })
}

fn parse_summary(text: &str) -> Result<Vec<Entry>, String> {
    let root = json(text)?;
    let structures = root["structures"].as_array().ok_or_else(unexpected)?;
    Ok(structures
        .iter()
        .filter_map(|structure| {
            let s = &structure["summary"];
            let entities = s["entities"].as_array()?;
            let exact = |key: &str| s[key].as_f64() == Some(1.0);
            let monomer = s["oligomeric_state"].as_str() == Some("MONOMER") && entities.len() == 1;
            if !(monomer && exact("sequence_identity") && exact("coverage")) {
                return None;
            }
            let name = s["model_identifier"].as_str()?;
            let accession = entities[0]["identifier"].as_str().unwrap_or(name);
            Some(Entry {
                accession: accession.to_owned(),
                name: name.to_owned(),
                url: s["model_url"].as_str()?.to_owned(),
                plddt: s["confidence_avg_local_score"].as_f64().map(|v| v as f32),
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(id: &str, state: &str, identity: f32, entities: usize) -> String {
        let entities = vec![r#"{"identifier":"P69905"}"#; entities].join(",");
        format!(
            r#"{{"summary":{{"model_identifier":"{id}","model_url":"{FILES}{id}.cif",
            "sequence_identity":{identity},"coverage":1.0,"confidence_avg_local_score":98.06,
            "oligomeric_state":"{state}","entities":[{entities}]}}}}"#
        )
    }

    #[test]
    fn prediction_json_gives_the_cif_url_and_plddt() {
        let body = r#"[{"uniprotAccession":"P69905-2","cifUrl":"other"},
            {"uniprotAccession":"P69905","modelEntityId":"AF-P69905-F1","globalMetricValue":98.06,
            "cifUrl":"https://alphafold.ebi.ac.uk/files/AF-P69905-F1-model_v6.cif"}]"#;
        let entry = parse_prediction(body, "P69905").unwrap();
        assert_eq!(entry.name, "AF-P69905-F1");
        assert!(entry.url.ends_with("model_v6.cif"));
        assert_eq!(entry.plddt, Some(98.06));
        assert!(parse_prediction("[]", "P69905").is_err());
    }

    #[test]
    fn sequence_summary_keeps_only_exact_monomer_matches() {
        let body = format!(
            r#"{{"structures":[{},{},{},{}]}}"#,
            summary("dimer", "HOMODIMER", 1.0, 1),
            summary("close", "MONOMER", 0.99, 1),
            summary("two", "MONOMER", 1.0, 2),
            summary("good", "MONOMER", 1.0, 1),
        );
        let found = parse_summary(&body).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "good");
        assert_eq!(found[0].accession, "P69905");
    }

    #[test]
    fn sequence_summary_with_no_match_is_an_empty_result_not_an_error() {
        assert!(parse_summary(r#"{"structures":[]}"#).unwrap().is_empty());
    }

    #[test]
    fn an_http_error_body_becomes_a_translated_message() {
        let body = r#"{"error":"Invalid identifier format."}"#;
        assert_eq!(
            http_error(400, body),
            "the server answered with error 400. Invalid identifier format."
        );
        crate::i18n::set_lang(crate::i18n::Lang::Es);
        let message = http_error(503, "<html>");
        crate::i18n::set_lang(crate::i18n::Lang::En);
        assert_eq!(message, "el servidor respondió con el error 503.");
    }

    #[test]
    fn a_model_outside_alphafold_is_not_downloaded() {
        let entry = Entry {
            accession: String::new(),
            name: String::new(),
            url: "https://example.com/x.cif".to_owned(),
            plddt: None,
        };
        assert!(download(entry).is_err());
    }

    #[test]
    #[ignore = "usa la red"]
    fn real_alphafold_p69905_opens() {
        for job in [
            by_accession("P69905"),
            by_sequence(
                "MVLSPADKTNVKAAWGKVGAHAGEYGAEALERMFLSFPTTKTYFPHFDLSHGSAQVKGHGKKVADALTNAVAHVDDMPNALSALSDLHAHKLRVDPVNFKLLSHCLLVTLAAHLPAEFTPAVHASLDKFLASVSTVLTSKYR*",
            ),
        ] {
            let found = job.rx.recv().unwrap().unwrap();
            let structure = crate::analysis::structure3d::parse(&found.text, &found.name).unwrap();
            assert!(structure.is_predicted);
            assert_eq!(structure.ca_trace(0)[0].1.len(), 142);
        }
    }
}
