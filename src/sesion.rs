// Sesion: las pestanas abiertas se guardan en %LOCALAPPDATA%\Berners\sesion.txt
// cada vez que cambian, asi se recuperan al volver a abrir Berners (tambien si se cerro de golpe).
//
// Formato (texto simple):
//   activa<TAB>2
//   https://es.wikipedia.org/<TAB>Wikipedia, la enciclopedia libre
//   ...

use std::path::PathBuf;

pub struct Guardada {
    pub url: String,
    pub titulo: String,
}

pub struct Sesion {
    pub pestanas: Vec<Guardada>,
    pub activa: usize,
}

fn archivo() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Berners").join("sesion.txt"))
}

/// Pasa la sesion a texto.
pub fn texto<'a>(pestanas: impl Iterator<Item = (&'a str, &'a str)>, activa: usize) -> String {
    let limpio = |s: &str| s.replace(['\t', '\r', '\n'], " ");
    let mut out = format!("activa\t{activa}\n");
    for (url, titulo) in pestanas {
        out.push_str(&format!("{}\t{}\n", limpio(url), limpio(titulo.trim())));
    }
    out
}

/// Lee el texto de una sesion. Devuelve None si no hay ninguna pestana valida.
pub fn leer(texto: &str) -> Option<Sesion> {
    let mut activa = 0;
    let mut pestanas = Vec::new();
    for linea in texto.lines() {
        let (a, b) = linea.split_once('\t').unwrap_or((linea, ""));
        if a == "activa" {
            activa = b.trim().parse().unwrap_or(0);
        } else if a.starts_with("http://") || a.starts_with("https://") {
            pestanas.push(Guardada { url: a.to_string(), titulo: b.to_string() });
        }
    }
    if pestanas.is_empty() {
        return None;
    }
    let activa = activa.min(pestanas.len() - 1);
    Some(Sesion { pestanas, activa })
}

pub fn cargar() -> Option<Sesion> {
    leer(&std::fs::read_to_string(archivo()?).ok()?)
}

/// Escribe primero un archivo aparte y luego lo cambia por el bueno:
/// si Berners se corta a mitad, la sesion anterior sigue entera.
pub fn guardar(texto: &str) {
    let Some(ruta) = archivo() else { return };
    let temporal = ruta.with_extension("tmp");
    if std::fs::write(&temporal, texto).is_ok() {
        let _ = std::fs::rename(&temporal, &ruta);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn guarda_y_lee() {
        let lista = [("https://a.com/", "Uno\tcon tab"), ("http://berners.localhost/", "")];
        let t = texto(lista.iter().map(|(u, t)| (*u, *t)), 1);
        let s = leer(&t).unwrap();
        assert_eq!(s.pestanas.len(), 2);
        assert_eq!(s.activa, 1);
        assert_eq!(s.pestanas[0].url, "https://a.com/");
        assert_eq!(s.pestanas[0].titulo, "Uno con tab");
    }

    #[test]
    fn ignora_lo_raro() {
        assert!(leer("").is_none());
        assert!(leer("activa\t3\njavascript:alert(1)\tx\n").is_none());
        let s = leer("activa\t9\nhttps://a.com/\tA\n").unwrap();
        assert_eq!(s.activa, 0);
    }
}
