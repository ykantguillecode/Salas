pub mod alphafold;
pub mod blast;
pub mod entrez;
pub mod nim;
pub mod plugins;
pub mod severo;
pub mod uniprot;

use std::io::Read;
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Tope de respuesta: más que esto se rechaza en vez de importar un fichero cortado.
const MAX_BODY: u64 = 100 * 1024 * 1024;

pub struct Hit {
    pub accession: String,
    pub name: String,
    pub description: String,
    pub length: Option<usize>,
}

/// `Nucleotide` y `Protein` son las bases del NCBI.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    UniProt,
    Nucleotide,
    Protein,
}

pub struct SearchJob {
    pub rx: Receiver<Result<Vec<Hit>, String>>,
    pub query: String,
    pub source: Source,
}

pub struct FetchJob {
    /// (nombre de fichero sugerido, texto)
    pub rx: Receiver<Result<(String, String), String>>,
    pub accession: String,
}

/// Percent-encoding de todo lo que no sea un carácter no reservado.
fn encode(q: &str) -> String {
    q.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn contact_error(e: &dyn std::fmt::Display) -> String {
    trf!(
        "could not contact the server: {e}",
        "no se pudo contactar con el servidor: {e}"
    )
}

fn call(url: &str) -> Result<ureq::Response, Box<ureq::Error>> {
    ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .build()
        .get(url)
        // UniProt comprime dos veces si se le pide gzip y `ureq` solo quita una capa.
        .set("Accept-Encoding", "identity")
        .call()
        .map_err(Box::new)
}

fn get(url: &str) -> Result<String, String> {
    read_body(call(url).map_err(|e| contact_error(&e))?)
}

fn read_body(response: ureq::Response) -> Result<String, String> {
    let mut body = String::new();
    response
        .into_reader()
        .take(MAX_BODY + 1)
        .read_to_string(&mut body)
        .map_err(|e| trf!("unreadable response: {e}", "respuesta ilegible: {e}"))?;
    if body.len() as u64 > MAX_BODY {
        return Err(tr!(
            "The response is larger than 100 MB.",
            "La respuesta supera los 100 MB."
        )
        .to_owned());
    }
    Ok(body)
}

fn json(text: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(text)
        .map_err(|e| trf!("unreadable response: {e}", "respuesta ilegible: {e}"))
}

fn unexpected() -> String {
    tr!(
        "unexpected response from the server",
        "respuesta inesperada del servidor"
    )
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_encoding_escapes_spaces_and_brackets() {
        assert_eq!(
            encode("HBB [Organism] a&b=ñ"),
            "HBB%20%5BOrganism%5D%20a%26b%3D%C3%B1"
        );
        assert_eq!(encode("NM_000518.5-~"), "NM_000518.5-~");
    }
}
