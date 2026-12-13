//! Répartiteur du contrat (feature `dispatch`) : noms tirés de la liste unique des méthodes,
//! requêtes enregistrées acceptées, erreurs typées (méthode inconnue, requête mal formée, méthode
//! d'octets sur la voie JSON), aller-retour réel sur un fichier factice, événements sérialisés.

mod common;

use std::path::PathBuf;
use std::time::Instant;

use common::{FAKE_TRACK, WAIT, engine_with_fake, engine_with_ffmpeg, fake_file, wait_index};
use ma_decode::fake::FakeSource;
use ma_engine::api::dispatch::{
    ByteBody, DispatchError, byte_methods, call_bytes, call_json, event_json, json_methods,
};
use ma_engine::api::{Event, FrameOutcome, JobId, JobState, SessionId, SessionState, ts};
use ma_testkit::corpus_file;
use serde_json::{Value, json};

fn recordings_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../contract/recordings")
}

#[test]
fn dispatch_names_match_the_contract_tables() {
    assert_eq!(
        json_methods().collect::<Vec<_>>(),
        ts::JSON_METHODS
            .iter()
            .map(|m| m.method)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        byte_methods().collect::<Vec<_>>(),
        ["frame_pixels", "syntax_bytes"]
    );
    assert_eq!(
        byte_methods().collect::<Vec<_>>(),
        ts::BYTE_METHODS
            .iter()
            .map(|m| m.method)
            .collect::<Vec<_>>()
    );
}

#[test]
fn recorded_requests_are_accepted() {
    // Moteur sans session ; réglages dans un dossier temporaire (`set_settings` des
    // enregistrements les écrit). Les chemins (`open`, exports) sont redirigés vers le dossier
    // temporaire du test, où rien n'existe : aucune écriture hors de lui.
    let t = engine_with_ffmpeg();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(recordings_dir())
        .expect("contract/recordings lisible")
        .map(|e| e.expect("entrée").path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();
    assert!(!entries.is_empty(), "aucun enregistrement");
    let mut calls = 0;
    for path in entries {
        let doc: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("lisible")).unwrap();
        for (i, call) in doc["calls"].as_array().unwrap().iter().enumerate() {
            let method = call["method"].as_str().unwrap();
            let mut request = call["request"].clone();
            let target = if method == "open" {
                request.get_mut("path")
            } else {
                request.get_mut("export").and_then(|e| e.get_mut("path"))
            };
            if let Some(p) = target {
                let name = p.as_str().unwrap().to_owned();
                *p = Value::from(t.files.path().join("absent").join(name).to_str().unwrap());
            }
            let what = format!("{} calls[{i}] {method}", path.display());
            match call_json(&t, method, request) {
                Ok(_) | Err(DispatchError::Api(_)) => {}
                Err(e) => panic!("{what} : {e:?}"),
            }
            calls += 1;
        }
    }
    assert!(calls > 0);
}

#[test]
fn unknown_method_is_reported() {
    let e = engine_with_ffmpeg();
    assert!(matches!(
        call_json(&e, "nope", json!({})),
        Err(DispatchError::UnknownMethod(m)) if m == "nope"
    ));
    // Une méthode JSON n'est pas une méthode d'octets.
    assert!(matches!(
        call_bytes(&e, "session", json!({})),
        Err(DispatchError::UnknownMethod(m)) if m == "session"
    ));
}

#[test]
fn malformed_request_names_the_method() {
    let e = engine_with_ffmpeg();
    let r = call_json(
        &e,
        "report_page",
        json!({ "session": 1, "from": { "type": "start" }, "limit": "x" }),
    );
    match r {
        Err(DispatchError::BadRequest { method, detail }) => {
            assert_eq!(method, "report_page");
            assert!(detail.contains("limit"), "{detail}");
        }
        other => panic!("BadRequest attendu : {other:?}"),
    }
    assert!(matches!(
        call_bytes(&e, "syntax_bytes", json!({ "session": 1 })),
        Err(DispatchError::BadRequest {
            method: "syntax_bytes",
            ..
        })
    ));
}

#[test]
fn byte_methods_are_refused_on_the_json_path() {
    let e = engine_with_ffmpeg();
    assert!(matches!(
        call_json(&e, "frame_pixels", json!({ "session": 1, "ticket": 1 })),
        Err(DispatchError::BytesMethod("frame_pixels"))
    ));
    assert!(matches!(
        call_json(&e, "syntax_bytes", json!({})),
        Err(DispatchError::BytesMethod("syntax_bytes"))
    ));
}

#[test]
fn every_byte_method_has_a_byte_path() {
    // Une méthode d'octets ajoutée à la liste unique sans branche dans `call_bytes` rendrait
    // `UnknownMethod` : chaque nom doit atteindre la relecture de sa requête.
    let e = engine_with_ffmpeg();
    for m in byte_methods() {
        assert!(
            matches!(
                call_bytes(&e, m, json!({})),
                Err(DispatchError::BadRequest { method, .. }) if method == m
            ),
            "{m}"
        );
        assert!(json_methods().all(|j| j != m), "{m} sur les deux voies");
    }
}

#[test]
fn dispatch_errors_read_as_sentences() {
    let e = engine_with_ffmpeg();
    let bad = call_json(
        &e,
        "report_page",
        json!({ "session": 1, "from": { "type": "start" }, "limit": "x" }),
    )
    .unwrap_err();
    let text = bad.to_string();
    assert!(
        text.starts_with("requête de « report_page » mal formée : limit"),
        "{text}"
    );
    assert_eq!(
        DispatchError::UnknownMethod("nope".into()).to_string(),
        "méthode inconnue : « nope »"
    );
    assert_eq!(
        DispatchError::BytesMethod("frame_pixels").to_string(),
        "« frame_pixels » rend des octets : elle ne s'appelle pas en JSON"
    );
    let api = call_json(&e, "structure", json!({ "session": 7 })).unwrap_err();
    assert!(matches!(api, DispatchError::Api(_)));
    assert!(api.to_string().starts_with("erreur du moteur : "), "{api}");
    let _: &dyn std::error::Error = &api;
}

#[test]
fn open_session_and_frame_bytes_round_trip() {
    let src = FakeSource::closed_gops(2, 10, 2);
    let t = engine_with_fake(&src, false);
    let path = fake_file(t.files.path(), &src);
    let session = call_json(&t, "open", json!({ "path": path.to_str().unwrap() })).expect("open");
    assert!(session.is_number(), "{session}");
    assert_eq!(
        common::wait_state(&t.rx, SessionState::Ready, WAIT).map(|s| json!(s)),
        Some(session.clone())
    );
    wait_index(&t, &t.rx);
    let state = call_json(&t, "session", json!({})).expect("session");
    assert_eq!(state["state"], json!("ready"), "{state}");

    let answer = call_json(
        &t,
        "request_frame",
        json!({
            "session": session,
            "request": { "video": FAKE_TRACK, "pres_idx": 3, "region": null,
                         "out_width": 64, "out_height": 36 },
        }),
    )
    .expect("request_frame");
    assert_eq!(answer["session"], session);
    let ticket = answer["value"].clone();
    let deadline = Instant::now() + WAIT;
    let descriptor = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let e = t.rx.recv_timeout(left).expect("événement Frame");
        if let Event::Frame {
            ticket: got,
            outcome,
            ..
        } = &e
            && json!(got) == ticket
        {
            match outcome {
                FrameOutcome::Ready { descriptor } => break descriptor.clone(),
                FrameOutcome::Failed { error } => panic!("image en échec : {error:?}"),
            }
        }
    };
    let body = call_bytes(
        &t,
        "frame_pixels",
        json!({ "session": session, "ticket": ticket }),
    )
    .expect("frame_pixels")
    .expect("pixels gardés");
    let ByteBody::Pixels(pixels) = &body else {
        panic!("Pixels attendu");
    };
    assert_eq!(body.len() as u64, descriptor.byte_len);
    assert!(!body.is_empty());
    let mut out = Vec::new();
    body.write_to(&mut out);
    assert_eq!(out, pixels.planes().concat());

    // Ticket inconnu : la méthode d'octets rend l'erreur du moteur.
    assert!(matches!(
        call_bytes(&t, "frame_pixels", json!({ "session": 99, "ticket": 1 })),
        Err(DispatchError::Api(_))
    ));
}

#[test]
fn syntax_bytes_round_trip() {
    let t = engine_with_ffmpeg();
    let path = corpus_file("es_h264");
    let session = call_json(&t, "open", json!({ "path": path.to_str().unwrap() })).expect("open");
    assert_eq!(
        common::wait_state(&t.rx, SessionState::Ready, WAIT).map(|s| json!(s)),
        Some(session.clone())
    );
    wait_index(&t, &t.rx);
    let video = call_json(&t, "session", json!({})).expect("session")["file"]["video"].clone();
    let request = json!({ "session": session, "video": video, "decode_idx": 2 });
    // Octets jamais lus sur le fil appelant : absents avant `syntax_frame`.
    assert!(matches!(
        call_bytes(&t, "syntax_bytes", request.clone()),
        Err(DispatchError::Api(_))
    ));
    let reply = call_json(&t, "syntax_frame", request.clone()).expect("syntax_frame");
    if reply["type"] == json!("deferred") {
        let job: JobId = serde_json::from_value(reply["job"].clone()).expect("tâche");
        let info = common::wait_job(&t.rx, job, WAIT);
        assert_eq!(info.state, JobState::Done);
    } else {
        assert_eq!(reply["type"], json!("ready"), "{reply}");
    }
    let body = call_bytes(&t, "syntax_bytes", request)
        .expect("syntax_bytes")
        .expect("corps");
    let ByteBody::Au(bytes) = &body else {
        panic!("Au attendu");
    };
    let s: SessionId = serde_json::from_value(session).unwrap();
    let v = u32::try_from(video.as_u64().unwrap()).unwrap();
    assert_eq!(bytes[..], t.syntax_bytes(s, v, 2).expect("octets")[..]);
    assert_eq!(body.len(), bytes.len());
    let mut out = vec![0xAA];
    body.write_to(&mut out);
    assert_eq!(out[0], 0xAA);
    assert_eq!(out[1..], bytes[..]);
}

#[test]
fn events_serialize_with_their_type_tag() {
    assert_eq!(event_json(&Event::Resync), json!({ "type": "resync" }));
}
