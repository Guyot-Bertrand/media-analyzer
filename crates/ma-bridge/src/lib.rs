//! Pont local de développement de M6a : expose le vrai moteur au navigateur. Un WebSocket
//! (`/ws`) porte les appels du contrat et les événements, des URL HTTP (`/bytes/…`) les octets
//! des méthodes de `EngineByteMethods` (forme des futures URL `frame://` de M6b), `/host/…` les
//! services d'hôte hors contrat (état d'un fichier, autocomplétion d'un chemin) ; les autres
//! chemins servent l'application construite. Toutes ces URL vivent sous [`URL_PREFIX`]
//! (`/media-analyzer/ws`, `/media-analyzer/bytes/…`, `/media-analyzer/host/…`,
//! `/media-analyzer/`) ; `/` et `/media-analyzer` y redirigent. Écoute sur 127.0.0.1 seulement,
//! avec jeton (aléatoire, imposé ou désactivé : [`Auth`]), contrôle d'origine et d'hôte (voir
//! [`security`]), un seul client, le dernier connecté (voir `ws`). Le mode de lancement
//! ([`Mode`]) et la version sont rendus par `GET /host/info` ; au premier plan, `POST /host/quit`
//! résout [`Bridge::quit_requested`]. Aucune logique métier : tout passe par le répartiteur
//! `ma_engine::api::dispatch`. Jamais livré.

mod bytes;
mod host;
pub mod protocol;
pub mod security;
mod server;
mod ws;

use std::path::PathBuf;

pub use host::{
    DirEntry, DirListing, FileStat, ListError, MAX_ENTRIES, MAX_LIST, PathEntry, complete_path,
    list_dir, stat_path,
};
pub use server::{Auth, Bridge, BridgeConfig, Mode};
pub use ws::{IDLE_CLOSE, IDLE_CLOSE_REASON, IDLE_TIMEOUT, MAX_MESSAGE, PING_EVERY};

/// Préfixe de toutes les URL du pont (interface, `/ws`, `/bytes/…`, `/host/…`) : l'application
/// a une adresse stable, `http://127.0.0.1:<port>/media-analyzer/` ; `/` et `/media-analyzer`
/// redirigent (308) vers `/media-analyzer/`.
pub const URL_PREFIX: &str = "/media-analyzer";

/// Usage du binaire.
pub const USAGE: &str = "usage : ma-bridge [--port N] [--static DIR] [--dev-origin URL]";

/// Lit les options du binaire (sans le nom du programme).
///
/// # Errors
/// Option inconnue, valeur manquante ou port invalide : message suivi de [`USAGE`].
pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<BridgeConfig, String> {
    let mut cfg = BridgeConfig::default();
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("valeur manquante pour {arg}\n{USAGE}"))
        };
        match arg.as_str() {
            "--port" => {
                let v = value()?;
                cfg.port = v
                    .parse()
                    .map_err(|_| format!("port invalide : « {v} »\n{USAGE}"))?;
            }
            "--static" => cfg.static_dir = Some(PathBuf::from(value()?)),
            "--dev-origin" => cfg.dev_origin = Some(value()?),
            _ => return Err(format!("option inconnue : « {arg} »\n{USAGE}")),
        }
    }
    Ok(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<BridgeConfig, String> {
        parse_args(args.iter().map(|a| (*a).to_owned()))
    }

    #[test]
    fn options_are_parsed() {
        assert_eq!(parse(&[]).unwrap(), BridgeConfig::default());
        assert_eq!(
            parse(&[
                "--port",
                "8080",
                "--static",
                "app/dist",
                "--dev-origin",
                "http://127.0.0.1:5173"
            ])
            .unwrap(),
            BridgeConfig {
                port: 8080,
                static_dir: Some(PathBuf::from("app/dist")),
                dev_origin: Some("http://127.0.0.1:5173".into()),
                auth: Auth::Random,
                mode: Mode::Dev,
                version: String::new(),
            }
        );
        let err = parse(&["--port", "x"]).unwrap_err();
        assert!(err.starts_with("port invalide : « x »"), "{err}");
        assert!(err.ends_with(USAGE));
        assert!(
            parse(&["--static"])
                .unwrap_err()
                .starts_with("valeur manquante pour --static")
        );
        assert!(
            parse(&["--token", "t"])
                .unwrap_err()
                .starts_with("option inconnue : « --token »")
        );
    }
}
