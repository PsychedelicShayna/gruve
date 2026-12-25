use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn silent_wav_is_kept_without_opening_a_stream() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join("silence.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..1025 {
        wav.write_sample(0i16).unwrap();
    }
    wav.finalize().unwrap();

    // Expose only a fixture sign-in reader. Never run an installed recorder.
    let stub = home.path().join("python3");
    fs::write(&stub, "#!/bin/sh\nprintf fixture").unwrap();
    fs::set_permissions(stub, fs::Permissions::from_mode(0o700)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_gruve-stream"))
        .env_clear()
        .env("PATH", home.path())
        .env("XDG_STATE_HOME", home.path())
        .arg("--wav")
        .arg(path)
        .arg("--events")
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    assert_eq!(output.stdout, b"{\"type\":\"done\"}\n");
    let files = fs::read_dir(home.path().join("gruve/stream"))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(
        files[0].metadata().unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(fs::read(files[0].path()).unwrap(), vec![0; 2050]);
}
