//! [`FfmpegDecoder`] : implémentation de [`Decoder`] sur libavcodec, et sa fabrique.

use std::os::raw::c_int;
use std::path::PathBuf;

use ma_decode::{
    Codec, ConvertPath, DecodeError, DecodeErrorKind, DecodeMode, Decoder, DecoderFactory,
    DecoderStats, ModePref, Planes, Received, Viewport,
};
use rsmpeg::avcodec::{AVCodec, AVCodecContext};
use rsmpeg::avutil::{AVFrame, AVHWDeviceContext};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;

use crate::cpu_scale::CpuScaler;
use crate::gpu_scale::{self, GpuScaler};
use crate::refusal::RefusalMemo;
use crate::{color, hw, packet};

/// Fabrique de [`FfmpegDecoder`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FfmpegFactory {
    /// Nœud DRM VA-API (`/dev/dri/renderD128`…) ; `None` : choix par défaut de `FFmpeg`.
    pub render_node: Option<PathBuf>,
}

/// Côté minimal (sortie ou région) accepté par la VPP VA-API (16 à 16384 pixels sur iHD).
const VPP_MIN_SIDE: u32 = 16;

impl FfmpegFactory {
    /// Ouvre un décodeur, sous son type concret (pour lire [`FfmpegDecoder::hw_unavailable`]).
    ///
    /// En [`ModePref::Auto`], essaie VA-API (un seul thread de décodage) ; si le périphérique ou
    /// le décodeur matériel ne s'ouvre pas, décode en logiciel et garde la cause de l'échec.
    pub fn open_decoder(&self, codec: Codec, pref: ModePref) -> Result<FfmpegDecoder, DecodeError> {
        let id = match codec {
            Codec::H264 => ffi::AV_CODEC_ID_H264,
            Codec::Hevc => ffi::AV_CODEC_ID_HEVC,
            Codec::Mpeg2 => ffi::AV_CODEC_ID_MPEG2VIDEO,
        };
        let dec = AVCodec::find_decoder(id).ok_or_else(|| DecodeError {
            kind: DecodeErrorKind::Unsupported,
            detail: format!("décodeur {codec:?} absent de libavcodec"),
        })?;
        if pref == ModePref::SoftwareOnly {
            return FfmpegDecoder::open(&dec, None);
        }
        let cause = match hw::vaapi_device(self.render_node.as_deref()) {
            Ok(dev) => match FfmpegDecoder::open(&dec, Some(dev)) {
                Ok(decoder) => return Ok(decoder),
                Err(e) => e.detail,
            },
            Err(cause) => cause,
        };
        let mut decoder = FfmpegDecoder::open(&dec, None)?;
        decoder.hw_unavailable = Some(cause);
        Ok(decoder)
    }
}

impl DecoderFactory for FfmpegFactory {
    /// Voir [`FfmpegFactory::open_decoder`].
    fn open(&self, codec: Codec, pref: ModePref) -> Result<Box<dyn Decoder>, DecodeError> {
        Ok(Box::new(self.open_decoder(codec, pref)?))
    }
}

/// Catégorie d'une erreur libavcodec de code `code`. `AVERROR_INVALIDDATA` : données invalides ;
/// toute autre erreur est imputée au GPU en mode matériel, sinon interne.
fn classify(code: Option<c_int>, hardware: bool) -> DecodeErrorKind {
    match code {
        Some(ffi::AVERROR_INVALIDDATA) => DecodeErrorKind::InvalidData,
        _ if hardware => DecodeErrorKind::Gpu,
        _ => DecodeErrorKind::Internal,
    }
}

/// Vrai si libavcodec signale l'image comme corrompue ou dissimulée.
fn is_corrupt(decode_error_flags: c_int, flags: c_int) -> bool {
    #[allow(clippy::cast_possible_wrap)]
    let corrupt = ffi::AV_FRAME_FLAG_CORRUPT as c_int;
    decode_error_flags != 0 || flags & corrupt != 0
}

/// Décodeur libavcodec, logiciel ou VA-API.
pub struct FfmpegDecoder {
    ctx: AVCodecContext,
    /// Un périphérique VA-API est attaché au contexte.
    hw_device: bool,
    mode: DecodeMode,
    threads: u32,
    stats: DecoderStats,
    /// Cause de l'échec d'ouverture VA-API en [`ModePref::Auto`].
    hw_unavailable: Option<String>,
    /// Chemin de conversion des images VA-API : [`ConvertPath::VaapiVpp`] si le périphérique
    /// offre la VPP (détecté à l'ouverture), sinon [`ConvertPath::VaapiMapped`].
    vaapi_path: ConvertPath,
    /// Réduction et recadrage des images VA-API (VPP).
    gpu: GpuScaler,
    /// Viewports (normalisés) que la VPP a refusés deux fois de suite : convertis sans VPP, puis
    /// réessayés après 250 conversions.
    vpp_refused: RefusalMemo,
    /// Réduction et recadrage des images logicielles (libswscale).
    cpu: CpuScaler,
    /// Matrice et plage brutes (`colorspace`, `color_range`) de la dernière image sortie.
    colors: Option<(ffi::AVColorSpace, ffi::AVColorRange)>,
    /// Les couleurs brutes ont changé au moins une fois dans le flux (voir `reset`).
    colors_changed: bool,
    /// Périphérique VA-API du contexte (nouvelle référence pour un contexte neuf).
    device: Option<AVHWDeviceContext>,
}

impl FfmpegDecoder {
    /// Contexte ouvert, avec le périphérique VA-API `device` s'il est donné (un seul thread :
    /// les threads d'images recyclent les surfaces pendant le transfert et n'apportent rien en
    /// VA-API), sinon en logiciel avec un nombre de threads automatique.
    ///
    /// Sans périphérique, le mode est [`DecodeMode::Software`] dès l'ouverture ; avec,
    /// [`DecodeMode::Unknown`] jusqu'à la première image (`FFmpeg` peut repasser en logiciel).
    fn open(dec: &AVCodec, device: Option<AVHWDeviceContext>) -> Result<Self, DecodeError> {
        let hw_device = device.is_some();
        let vaapi_path = match &device {
            Some(dev) if hw::has_vpp(dev) => ConvertPath::VaapiVpp,
            _ => ConvertPath::VaapiMapped,
        };
        let ctx = Self::context(dec, device.clone())?;
        // Après l'ouverture, `thread_count` vaut le nombre de threads retenu : la sortie est
        // retardée d'autant d'images (défaut n° 1 du spike).
        let threads = u32::try_from(ctx.thread_count).unwrap_or(1).max(1);
        Ok(FfmpegDecoder {
            ctx,
            hw_device,
            mode: if hw_device {
                DecodeMode::Unknown
            } else {
                DecodeMode::Software
            },
            threads,
            stats: DecoderStats::default(),
            hw_unavailable: None,
            vaapi_path,
            gpu: GpuScaler::default(),
            vpp_refused: RefusalMemo::default(),
            cpu: CpuScaler::default(),
            colors: None,
            colors_changed: false,
            device,
        })
    }

    /// Contexte de décodage ouvert pour `dec`, sur le périphérique VA-API `device` s'il est donné
    /// (un seul thread), sinon en logiciel (nombre de threads automatique).
    fn context(
        dec: &AVCodec,
        device: Option<AVHWDeviceContext>,
    ) -> Result<AVCodecContext, DecodeError> {
        let mut ctx = AVCodecContext::new(dec);
        let hw_device = device.is_some();
        if let Some(dev) = device {
            ctx.set_hw_device_ctx(dev);
        }
        // SAFETY: contexte alloué, pas encore ouvert ; `thread_count` est un simple entier lu à
        // l'ouverture (0 : nombre automatique).
        unsafe { (*ctx.as_mut_ptr()).thread_count = c_int::from(hw_device) };
        ctx.open(None).map_err(|e| DecodeError {
            kind: if hw_device {
                DecodeErrorKind::Device
            } else {
                DecodeErrorKind::Internal
            },
            detail: format!("ouverture du décodeur : {e}"),
        })?;
        Ok(ctx)
    }

    /// Contexte neuf, de même codec et sur le même périphérique que le contexte courant.
    fn fresh_context(&self) -> Result<AVCodecContext, DecodeError> {
        let dec = AVCodec::find_decoder(self.ctx.codec_id).ok_or_else(|| DecodeError {
            kind: DecodeErrorKind::Internal,
            detail: "décodeur absent à la réouverture".into(),
        })?;
        Self::context(&dec, self.device.clone())
    }

    /// Diagnostic : pourquoi VA-API n'a pas pu être ouvert alors que [`ModePref::Auto`] était
    /// demandé (périphérique absent, décodeur matériel refusé). `None` si VA-API est ouvert ou
    /// n'a pas été demandé. Un profil non pris en charge n'apparaît pas ici : il se lit sur
    /// [`Decoder::mode`].
    #[must_use]
    pub fn hw_unavailable(&self) -> Option<&str> {
        self.hw_unavailable.as_deref()
    }

    /// Diagnostic : nombre de graphes de filtres VA-API (VPP) en cache, 4 au plus.
    #[must_use]
    pub fn gpu_graphs(&self) -> usize {
        self.gpu.graphs()
    }

    /// Force le chemin de conversion des images VA-API : [`ConvertPath::VaapiMapped`] (projection
    /// et conversion CPU, comme sans VPP) ou [`ConvertPath::VaapiTransfer`] (transfert complet
    /// puis conversion CPU). Réservé aux tests et aux bancs : par défaut, le chemin est détecté à
    /// l'ouverture. Tout autre chemin est ignoré.
    pub fn force_vaapi_path(&mut self, path: ConvertPath) {
        if matches!(path, ConvertPath::VaapiMapped | ConvertPath::VaapiTransfer) {
            self.vaapi_path = path;
        }
    }

    /// Chemin de conversion des images VA-API : [`ConvertPath::VaapiVpp`] si le périphérique
    /// offre la VPP (détecté à l'ouverture), sinon [`ConvertPath::VaapiMapped`], ou le chemin
    /// forcé par [`FfmpegDecoder::force_vaapi_path`].
    #[must_use]
    pub fn vaapi_path(&self) -> ConvertPath {
        self.vaapi_path
    }

    /// Conversion d'une image VA-API sans VPP : projection en lecture (ou, si elle échoue, ou
    /// si [`ConvertPath::VaapiTransfer`] est forcé, transfert complet), puis réduction ou
    /// recadrage par le CPU. La surface entière passe en RAM : compté comme transfert pleine
    /// résolution.
    fn convert_without_vpp(
        &mut self,
        frame: &AVFrame,
        vp: &Viewport,
    ) -> Result<(Planes, ConvertPath), DecodeError> {
        let mapped = if self.vaapi_path == ConvertPath::VaapiTransfer {
            None
        } else {
            let mapped = hw::map_read(frame).ok();
            if mapped.is_none() && self.vaapi_path == ConvertPath::VaapiMapped {
                // Projection refusée par le pilote : inutile de la retenter à chaque image. (En
                // mode VPP, la projection n'est qu'un repli par viewport : le chemin reste VPP.)
                self.vaapi_path = ConvertPath::VaapiTransfer;
            }
            mapped
        };
        let (ram, path) = if let Some(m) = mapped {
            (m, ConvertPath::VaapiMapped)
        } else {
            let mut sw = AVFrame::new();
            sw.hwframe_transfer_data(frame)
                .map_err(|e| Self::gpu(format!("transfert GPU → RAM : {e}")))?;
            (sw, ConvertPath::VaapiTransfer)
        };
        self.stats.full_res_transfers += 1;
        // La surface en RAM a la taille codée : la région se décale du rognage gauche et haut que
        // `FFmpeg` laisse aux images matérielles.
        let (x, y) = gpu_scale::crop_origin(frame);
        let mut coded = *vp;
        coded.region.x += x;
        coded.region.y += y;
        Ok((self.cpu.scale(&ram, &coded)?, path))
    }

    /// Conversion d'une image VA-API : VPP si elle est offerte et accepte `vp`, sinon projection
    /// et conversion CPU (`convert_without_vpp`). Un viewport refusé par la VPP est annoncé
    /// [`ConvertPath::VaapiVppRefused`].
    fn convert_vaapi(
        &mut self,
        frame: &AVFrame,
        vp: &Viewport,
    ) -> Result<(Planes, ConvertPath), DecodeError> {
        if self.vaapi_path != ConvertPath::VaapiVpp {
            return self.convert_without_vpp(frame, vp);
        }
        self.vpp_refused.tick();
        if self.vpp_refuses(vp) {
            return self.refused(frame, vp);
        }
        let image = self.gpu.scale(frame, vp);
        self.stats.full_res_transfers += std::mem::take(&mut self.gpu.full_res_transfers);
        if let Ok(image) = image {
            self.vpp_refused.succeeded(vp);
            return Ok((image, ConvertPath::VaapiVpp));
        }
        // Viewport valide que la VPP ne sait pas produire (ou erreur passagère) : projection et
        // conversion CPU pour cette image, sans repli logiciel. Après deux échecs consécutifs, le
        // graphe n'est plus essayé pendant 250 conversions. Une vraie panne du GPU échoue aussi
        // dans la conversion CPU et remonte alors en `Gpu`.
        self.vpp_refused.failed(*vp);
        self.refused(frame, vp)
    }

    /// Conversion sans VPP d'un viewport que la VPP refuse.
    fn refused(
        &mut self,
        frame: &AVFrame,
        vp: &Viewport,
    ) -> Result<(Planes, ConvertPath), DecodeError> {
        let (image, _) = self.convert_without_vpp(frame, vp)?;
        Ok((image, ConvertPath::VaapiVppRefused))
    }

    /// La VPP ne peut pas produire `vp` : sortie ou région sous sa taille minimale, ou viewport
    /// refusé par le mémo.
    fn vpp_refuses(&self, vp: &Viewport) -> bool {
        [vp.out.w, vp.out.h, vp.region.w, vp.region.h]
            .iter()
            .any(|&side| side < VPP_MIN_SIDE)
            || self.vpp_refused.refuses(vp)
    }

    /// Le décodage est matériel, ou peut l'être (aucune image encore vue).
    fn hardware(&self) -> bool {
        self.hw_device && self.mode != DecodeMode::Software
    }

    fn error(&self, op: &str, e: &RsmpegError) -> DecodeError {
        DecodeError {
            kind: classify(e.raw_error(), self.hardware()),
            detail: format!("{op} : {e}"),
        }
    }

    fn gpu(detail: String) -> DecodeError {
        DecodeError {
            kind: DecodeErrorKind::Gpu,
            detail,
        }
    }

    /// Traite une image sortie du décodeur : synchronisation VA-API, puis conversion si `want`
    /// la demande.
    fn output(
        &mut self,
        frame: &AVFrame,
        want: &dyn Fn(i64) -> Option<Viewport>,
    ) -> Result<Received, DecodeError> {
        let pts = frame.best_effort_timestamp;
        let vaapi = frame.format == ffi::AV_PIX_FMT_VAAPI;
        self.mode = if vaapi {
            DecodeMode::Hardware
        } else {
            DecodeMode::Software
        };
        if vaapi {
            hw::sync(frame).map_err(Self::gpu)?;
        }
        let Some(vp) = want(pts) else {
            return Ok(Received::Discarded { pts });
        };
        // Taille d'affichage : `FFmpeg` rogne les images logicielles, mais n'applique aux images
        // matérielles que le rognage droit et bas (le gauche et le haut restent dans `crop_*`).
        let full = gpu_scale::display_size(frame);
        // Couleurs lues sur l'image décodée, avant toute mise à l'échelle : elles suivent chaque
        // image (changement de séquence en cours de flux compris).
        let color = color::of_frame(frame, full.h);
        let raw = (frame.colorspace, frame.color_range);
        self.colors_changed |= self.colors.is_some_and(|prev| prev != raw);
        self.colors = Some(raw);
        let vp = vp.normalized(full).map_err(|e| DecodeError {
            kind: DecodeErrorKind::Unsupported,
            detail: format!(
                "viewport : {e} ({vp:?} pour une image {}x{})",
                full.w, full.h
            ),
        })?;
        // Réduction (8 bits) ou région 1:1 (profondeur native) : seule l'image affichée est
        // transférée en RAM.
        let (image, path) = if vaapi {
            self.convert_vaapi(frame, &vp)?
        } else {
            (self.cpu.scale(frame, &vp)?, ConvertPath::Software)
        };
        self.stats.converted += 1;
        self.stats.path = path;
        Ok(Received::Frame {
            pts,
            image,
            corrupt: is_corrupt(frame.decode_error_flags, frame.flags),
            full,
            color,
        })
    }
}

impl Decoder for FfmpegDecoder {
    fn mode(&self) -> DecodeMode {
        self.mode
    }

    fn latency(&self) -> u32 {
        self.threads
    }

    /// Périphérique attaché, mais images logicielles reçues : `FFmpeg` est repassé en logiciel
    /// (profil refusé par le GPU) sur le contexte ouvert avec un seul thread.
    fn silent_software(&self) -> bool {
        self.hw_device && self.mode == DecodeMode::Software
    }

    fn send(&mut self, pts: i64, au: &[u8]) -> Result<(), DecodeError> {
        let pkt = packet::packet(pts, au)?;
        match self.ctx.send_packet(Some(&pkt)) {
            Ok(()) => Ok(()),
            // Contrat : `receive` jusqu'à `NeedInput` avant chaque `send`, et pas de `send` après
            // `send_eof` sans `reset`.
            Err(e @ (RsmpegError::DecoderFullError | RsmpegError::DecoderFlushedError)) => {
                Err(DecodeError {
                    kind: DecodeErrorKind::Internal,
                    detail: format!("send_packet hors contrat : {e}"),
                })
            }
            Err(e) => Err(self.error("send_packet", &e)),
        }
    }

    fn send_eof(&mut self) -> Result<(), DecodeError> {
        match self.ctx.send_packet(None) {
            Ok(()) | Err(RsmpegError::DecoderFlushedError) => Ok(()),
            Err(e) => Err(self.error("send_packet (fin de flux)", &e)),
        }
    }

    fn receive(&mut self, want: &dyn Fn(i64) -> Option<Viewport>) -> Result<Received, DecodeError> {
        match self.ctx.receive_frame() {
            Ok(frame) => self.output(&frame, want),
            Err(RsmpegError::DecoderDrainError) => Ok(Received::NeedInput),
            Err(RsmpegError::DecoderFlushedError) => Ok(Received::Drained),
            Err(e) => Err(self.error("receive_frame", &e)),
        }
    }

    fn reset(&mut self) {
        // Couleurs changées en cours de flux : libavcodec ne réécrit la matrice et la plage du
        // contexte (et de ses threads) qu'à l'activation d'un SPS qui les déclare. Après un saut,
        // une image d'une séquence sans couleurs déclarées hériterait de celles de la séquence
        // décodée avant : contexte neuf à chaque saut, dès qu'un tel changement a été vu dans le
        // flux (cas rare ; jamais pour un flux aux couleurs constantes).
        if self.colors_changed
            && let Ok(ctx) = self.fresh_context()
        {
            self.ctx = ctx;
        }
        self.ctx.flush_buffers();
    }

    fn stats(&self) -> DecoderStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_are_classified() {
        let invalid = Some(ffi::AVERROR_INVALIDDATA);
        let other = Some(ffi::AVERROR(ffi::EIO));
        assert_eq!(classify(invalid, false), DecodeErrorKind::InvalidData);
        assert_eq!(classify(invalid, true), DecodeErrorKind::InvalidData);
        assert_eq!(classify(other, true), DecodeErrorKind::Gpu);
        assert_eq!(classify(None, true), DecodeErrorKind::Gpu);
        assert_eq!(classify(other, false), DecodeErrorKind::Internal);
        assert_eq!(classify(None, false), DecodeErrorKind::Internal);
    }

    #[test]
    fn corrupt_flags() {
        assert!(!is_corrupt(0, 0));
        #[allow(clippy::cast_possible_wrap)]
        let concealed = ffi::FF_DECODE_ERROR_CONCEALMENT_ACTIVE as c_int;
        assert!(is_corrupt(concealed, 0));
        #[allow(clippy::cast_possible_wrap)]
        let corrupt = ffi::AV_FRAME_FLAG_CORRUPT as c_int;
        assert!(is_corrupt(0, corrupt));
        // Un autre drapeau d'image (clé) ne compte pas.
        assert!(!is_corrupt(0, 2));
    }

    #[test]
    fn hardware_flag_follows_the_detected_mode() {
        let dec = AVCodec::find_decoder(ffi::AV_CODEC_ID_H264).unwrap();
        let mut d = FfmpegDecoder::open(&dec, None).unwrap();
        assert_eq!(d.mode(), DecodeMode::Software, "sans périphérique");
        assert!(!d.hardware() && !d.silent_software());
        d.hw_device = true;
        d.mode = DecodeMode::Unknown;
        assert!(d.hardware(), "mode inconnu : peut-être matériel");
        assert!(!d.silent_software());
        d.mode = DecodeMode::Software;
        assert!(!d.hardware(), "repli silencieux de FFmpeg détecté");
        assert!(d.silent_software());
        let e = d.error(
            "op",
            &RsmpegError::ReceiveFrameError(ffi::AVERROR(ffi::EIO)),
        );
        assert_eq!(e.kind, DecodeErrorKind::Internal);
        assert!(e.detail.starts_with("op : "));
        d.mode = DecodeMode::Hardware;
        assert!(d.hardware() && !d.silent_software());
    }

    #[test]
    fn send_after_eof_breaks_the_contract() {
        let dec = AVCodec::find_decoder(ffi::AV_CODEC_ID_H264).unwrap();
        let mut d = FfmpegDecoder::open(&dec, None).unwrap();
        d.send_eof().unwrap();
        let err = d.send(0, &[0, 0, 1, 0x65, 0x88]).unwrap_err();
        assert_eq!(err.kind, DecodeErrorKind::Internal);
        assert!(err.detail.contains("hors contrat"), "{err}");
    }
}
