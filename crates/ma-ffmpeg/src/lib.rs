//! Liaison `FFmpeg` de Media Analyzer : implémentation du trait [`ma_decode::Decoder`] sur
//! libavcodec (via rsmpeg), en logiciel et en VA-API.
//!
//! C'est la **seule** crate du projet où `unsafe` est permis (voir `Cargo.toml`) : chaque bloc
//! porte un commentaire `// SAFETY:`. `FFmpeg` ne démultiplexe pas : il reçoit les unités d'accès
//! (AU) de la source, une par paquet.
//!
//! - [`FfmpegFactory`] ouvre un [`FfmpegDecoder`] ; en [`ma_decode::ModePref::Auto`], il essaie
//!   VA-API et laisse `FFmpeg` repasser silencieusement en logiciel si le profil n'est pas pris en
//!   charge : le mode réel est déduit du format des images produites.
//! - [`vaapi_available`] indique si un périphérique VA-API peut être ouvert, [`vaapi_has_vpp`]
//!   s'il offre aussi le traitement vidéo (VPP).

#![deny(unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]

mod cpu_scale;
mod decoder;
mod gpu_scale;
mod hw;
mod packet;
mod planes;
mod refusal;

pub use decoder::{FfmpegDecoder, FfmpegFactory};
pub use hw::{vaapi_available, vaapi_has_vpp};
pub use packet::MAX_AU_BYTES;

/// Feature `FFmpeg` retenue à la compilation (`ffmpeg6`, `ffmpeg7` ou `ffmpeg8`) : la plus haute
/// activée (la feature par défaut `ffmpeg6` reste active à côté d'une autre). Imprimée par
/// `media-analyzer --version`.
pub const FFMPEG_FEATURE: &str = if cfg!(feature = "ffmpeg8") {
    "ffmpeg8"
} else if cfg!(feature = "ffmpeg7") {
    "ffmpeg7"
} else {
    "ffmpeg6"
};

/// Version de la bibliothèque `FFmpeg` chargée (`av_version_info`), réduite à `[0-9A-Za-z.+~-]`.
#[must_use]
pub fn version() -> String {
    // SAFETY: `av_version_info` n'a pas de condition d'appel et rend une chaîne statique terminée par
    // un octet nul, ou un pointeur nul (écarté).
    let raw = unsafe {
        let p = rsmpeg::ffi::av_version_info();
        if p.is_null() {
            return String::new();
        }
        std::ffi::CStr::from_ptr(p)
    };
    raw.to_string_lossy()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '+' | '~' | '-'))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_is_plain_and_not_empty() {
        let v = super::version();
        assert_ne!(v, "");
        assert!(
            v.chars()
                .all(|c| c.is_ascii_alphanumeric() || ".+~-".contains(c)),
            "{v}"
        );
    }
}
