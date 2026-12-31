//! Predicción de estructura con ESMFold en NVIDIA NIM.

use std::time::Duration;

use super::alphafold::{Found, PredictionJob, http_error, protein};
use super::{contact_error, json, read_body, unexpected};

const URL: &str = "https://health.api.nvidia.com/v1/biology/nvidia/esmfold";

pub const MAX_ESMFOLD_RESIDUES: usize = 1024;

pub fn esmfold(api_key: &str, sequence: &str) -> PredictionJob {
    let key = api_key.trim().to_owned();
    let sequence = protein(sequence);
    let residues = sequence.len();
    let label = trf!(
        "a sequence of {residues} aa",
        "una secuencia de {residues} aa"
    );
    PredictionJob::spawn(label, move || {
        check(&key, &sequence)?;
        post(&key, &sequence).map_err(|e| redact(&e, &key))
    })
}

/// Lo que se rechaza sin llegar a enviar nada.
fn check(key: &str, sequence: &str) -> Result<(), String> {
    // `ureq` cita la cabecera entera en su error si la clave trae caracteres raros.
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(tr!(
            "The NVIDIA API key in Settings is not valid.",
            "La clave de API de NVIDIA de los Ajustes no es válida."
        )
        .to_owned());
    }
    if sequence.is_empty() || !sequence.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(tr!(
            "The sequence must contain only amino-acid letters.",
            "La secuencia solo puede contener letras de aminoácidos."
        )
        .to_owned());
    }
    if sequence.len() > MAX_ESMFOLD_RESIDUES {
        return Err(trf!(
            "ESMFold accepts at most {MAX_ESMFOLD_RESIDUES} residues.",
            "ESMFold admite como mucho {MAX_ESMFOLD_RESIDUES} residuos."
        ));
    }
    Ok(())
}

fn redact(message: &str, key: &str) -> String {
    message.replace(key, "***")
}

// shortcut: el formato de respuesta de la API ESMFold de NIM ({"pdbs":[…]}) no está verificado
// contra el servicio real; si cambia, el error sale por pantalla sin romper nada. Verificar con
// una clave real.
fn post(key: &str, sequence: &str) -> Result<Found, String> {
    let response = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(300))
        .build()
        .post(URL)
        .set("Authorization", &format!("Bearer {key}"))
        .set("Accept", "application/json")
        .set("Content-Type", "application/json")
        .send_string(&serde_json::json!({ "sequence": sequence }).to_string());
    match response {
        Ok(response) => parse(&read_body(response)?),
        Err(ureq::Error::Status(code, response)) => {
            Err(http_error(code, &read_body(response).unwrap_or_default()))
        }
        Err(e) => Err(contact_error(&e)),
    }
}

fn parse(body: &str) -> Result<Found, String> {
    let root = json(body)?;
    let pdb = root["pdbs"][0].as_str().ok_or_else(unexpected)?;
    Ok(Found {
        accession: String::new(),
        text: pdb.to_owned(),
        name: "ESMFold".to_owned(),
        plddt_mean: None,
        attribution: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn esmfold_response_pdbs_field_is_read() {
        let found = parse(r#"{"pdbs":["ATOM      1"]}"#).unwrap();
        assert_eq!(found.text, "ATOM      1");
        assert!(parse(r#"{"pdbs":[]}"#).is_err());
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn a_sequence_over_the_limit_is_rejected_before_the_request() {
        let long = "A".repeat(MAX_ESMFOLD_RESIDUES + 1);
        assert!(check("nvapi-x", &long).unwrap_err().contains("1024"));
        assert!(check("nvapi-x", &long[1..]).is_ok());
        assert!(check("nvapi-x", "MK*A").is_err());
    }

    #[test]
    fn the_api_key_never_appears_in_the_error_message() {
        let key = "nvapi-secret";
        let body = format!(r#"{{"detail":"bad key {key}"}}"#);
        assert!(!redact(&http_error(401, &body), key).contains("secret"));
        // Una clave con saltos de línea no llega a la petición.
        let error = check("nvapi-sec\nret", "MKA").unwrap_err();
        assert!(!error.contains("sec"));
    }
}
