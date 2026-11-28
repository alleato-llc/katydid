//! The `katydid` binary, end to end: arguments in; files, stdout, stderr and
//! an exit code out.
//!
//! Every test that produces an image checks the image itself, not only that
//! `reveal` can read it back. [`check_image`] opens the output with the
//! `image` crate, the way any other program would: it must really be a file
//! of the format asked for, the size of the cover, and showing the cover's
//! picture to within what the mode is allowed to change. Then the note is
//! revealed and compared. An image that katydid can read but nothing else
//! can open, or one that visibly damages the cover, fails here.

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use katydid_fixtures::{
    decode_as, max_difference, mean_difference, noise, pixels, prose, workdir, ImageFormat,
    RgbaImage, COVER_SIZE,
};

// --- running the binary -------------------------------------------------------

/// Run `katydid` in `dir` with no terminal, no inherited password, and
/// optional stdin.
fn run_with(dir: &Path, args: &[&str], stdin: Option<&[u8]>, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_katydid"));
    cmd.current_dir(dir)
        .args(args)
        .env_remove("KATYDID_PASSWORD")
        .envs(env.iter().copied())
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().unwrap();
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input).unwrap();
    }
    child.wait_with_output().unwrap()
}

fn run(dir: &Path, args: &[&str]) -> Output {
    run_with(dir, args, None, &[])
}

fn ok(out: &Output) -> &Output {
    assert!(
        out.status.success(),
        "expected success\nstdout: {}\nstderr: {}",
        text(&out.stdout),
        text(&out.stderr)
    );
    out
}

fn fails(out: &Output, needle: &str) {
    assert_eq!(out.status.code(), Some(1), "stderr: {}", text(&out.stderr));
    let err = text(&out.stderr);
    assert!(err.starts_with("katydid: "), "{err}");
    assert!(err.contains(needle), "expected {needle:?} in: {err}");
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The value of a top-level field in the CLI's flat JSON output.
fn field(json: &str, name: &str) -> String {
    let start = json
        .find(&format!("\"{name}\":"))
        .unwrap_or_else(|| panic!("no {name} in {json}"))
        + name.len()
        + 3;
    json[start..]
        .split([',', '}'])
        .next()
        .unwrap()
        .trim_matches('"')
        .to_string()
}

// --- checking the output image ------------------------------------------------

/// How far an output image may differ from its cover.
#[derive(Clone, Copy, Debug)]
enum Fidelity {
    /// Pixel for pixel the cover (`meta` over a lossless conversion).
    Identical,
    /// Each color sample moved by at most this much (`lsb`: 1, or 3 with two
    /// bits). Alpha untouched.
    Within(u8),
    /// A lossy encoding: recognisably the same picture, but not exact. The
    /// number is the largest acceptable *average* difference per sample.
    Lossy(f64),
}

/// Open `name` independently of katydid and check it is a `format` image of
/// the cover's size showing the cover's picture to within `fidelity`.
fn check_image(dir: &Path, name: &str, format: ImageFormat, fidelity: Fidelity) -> RgbaImage {
    let cover = pixels(COVER_SIZE.0, COVER_SIZE.1);
    let image = decode_as(&dir.join(name), format, COVER_SIZE);
    let (max, mean) = (
        max_difference(&cover, &image),
        mean_difference(&cover, &image),
    );
    match fidelity {
        Fidelity::Identical => assert_eq!(max, 0, "{name}: the pixels changed"),
        Fidelity::Within(limit) => {
            assert!(
                max <= limit,
                "{name}: a sample moved by {max}, more than {limit}"
            );
            assert!(
                max > 0,
                "{name}: no pixel changed, so nothing was embedded in them"
            );
            // Alpha is never a carrier.
            assert!(
                cover
                    .pixels()
                    .zip(image.pixels())
                    .all(|(a, b)| a[3] == b[3]),
                "{name}: alpha changed"
            );
        }
        Fidelity::Lossy(limit) => {
            assert!(
                mean <= limit,
                "{name}: average difference {mean:.2} is more than {limit}"
            );
            assert!(max > 0, "{name}: a lossy image identical to its cover");
        }
    }
    image
}

/// Reveal `image` and return the note printed to stdout.
fn revealed(dir: &Path, image: &str, password: Option<&str>) -> Vec<u8> {
    let mut args = vec!["reveal", image];
    if let Some(password) = password {
        args.extend(["-p", password]);
    }
    ok(&run(dir, &args)).stdout.clone()
}

// --- hiding and revealing -----------------------------------------------------

#[test]
fn hide_then_reveal_text_with_defaults() {
    let dir = workdir();
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "meet at noon",
            "-p",
            "pw",
            "--kdf",
            "light",
        ],
    );
    ok(&out);
    assert!(out.stdout.is_empty(), "status belongs on stderr");
    let report = text(&out.stderr);
    assert!(report.starts_with("Hidden in cover-copy.png\n"), "{report}");
    assert!(
        report.contains("Used 85 of 28800 bytes (Lossless (pixel LSB), AES-256-GCM (standard))"),
        "{report}"
    );
    assert!(
        report.contains("Note: plain text (text/plain), 12 bytes, stored uncompressed"),
        "{report}"
    );

    // The image: a real WebP, the cover's picture, each sample within one.
    check_image(
        dir.path(),
        "cover-copy.png",
        ImageFormat::Png,
        Fidelity::Within(1),
    );

    let out = run(dir.path(), &["reveal", "cover-copy.png", "-p", "pw"]);
    ok(&out);
    // Piped stdout gets the note's exact bytes: no added newline.
    assert_eq!(out.stdout, b"meet at noon");
    let report = text(&out.stderr);
    assert!(
        report.starts_with(
            "Found a note: Lossless (pixel LSB), 1 bit(s) per sample, AES-256-GCM (standard)\n"
        ),
        "{report}"
    );
    assert!(
        report.contains("plain text (text/plain), stored uncompressed"),
        "{report}"
    );
}

/// One row of the matrix: output name, mode flag, cipher, extra flags, the
/// format the file must really be, and how close to the cover it must stay.
type Case = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    ImageFormat,
    Fidelity,
);

#[test]
fn every_format_and_mode_produces_a_real_image_carrying_the_note() {
    let dir = workdir();
    let d = dir.path();
    let cases: [Case; 15] = [
        (
            "n.tiff",
            "lsb",
            "aes",
            &[],
            ImageFormat::Tiff,
            Fidelity::Within(1),
        ),
        (
            "o.tif",
            "meta",
            "none",
            &[],
            ImageFormat::Tiff,
            Fidelity::Identical,
        ),
        (
            "j.png",
            "lsb",
            "aes",
            &[],
            ImageFormat::Png,
            Fidelity::Within(1),
        ),
        (
            "k.png",
            "meta",
            "none",
            &[],
            ImageFormat::Png,
            Fidelity::Identical,
        ),
        (
            "l.jpg",
            "robust",
            "aes",
            &[],
            ImageFormat::Jpeg,
            Fidelity::Lossy(8.0),
        ),
        (
            "m.jpeg",
            "meta",
            "threefish-256",
            &[],
            ImageFormat::Jpeg,
            Fidelity::Lossy(6.0),
        ),
        (
            "a.webp",
            "lsb",
            "none",
            &[],
            ImageFormat::WebP,
            Fidelity::Within(1),
        ),
        (
            "b.webp",
            "lsb",
            "aes",
            &["--bits", "2"],
            ImageFormat::WebP,
            Fidelity::Within(3),
        ),
        (
            "c.webp",
            "robust",
            "xchacha20-poly1305",
            &[],
            ImageFormat::WebP,
            Fidelity::Lossy(8.0),
        ),
        (
            "d.webp",
            "meta",
            "threefish-512",
            &[],
            ImageFormat::WebP,
            Fidelity::Identical,
        ),
        (
            "e.avif",
            "robust",
            "chacha20-poly1305",
            &[],
            ImageFormat::Avif,
            Fidelity::Lossy(8.0),
        ),
        (
            "f.avif",
            "meta",
            "threefish-1024",
            &[],
            ImageFormat::Avif,
            Fidelity::Lossy(4.0),
        ),
        // The plain-word aliases for modes and ciphers.
        (
            "g.webp",
            "lossless",
            "aes",
            &[],
            ImageFormat::WebP,
            Fidelity::Within(1),
        ),
        (
            "h.avif",
            "lossy",
            "foxtrot",
            &[],
            ImageFormat::Avif,
            Fidelity::Lossy(8.0),
        ),
        (
            "i.webp",
            "container",
            "dorado",
            &[],
            ImageFormat::WebP,
            Fidelity::Identical,
        ),
    ];
    for (out_name, mode, cipher, extra, format, fidelity) in cases {
        let note = format!("note for {out_name}");
        let mut args = vec![
            "hide",
            "cover.png",
            "-o",
            out_name,
            "-m",
            mode,
            "-c",
            cipher,
            "-t",
            &note,
            "-p",
            "pw",
            "--kdf",
            "light",
        ];
        args.extend_from_slice(extra);
        ok(&run(d, &args));
        check_image(d, out_name, format, fidelity);
        assert_eq!(
            text(&revealed(d, out_name, Some("pw"))),
            note,
            "{out_name} {mode} {cipher}"
        );
    }
}

#[test]
fn the_output_is_a_function_of_the_input_unless_a_cipher_randomizes_it() {
    let dir = workdir();
    let d = dir.path();
    // No cipher, no password: nothing random anywhere, so the same command
    // gives the same bytes. (This is what would make a stored expected image
    // possible; the bytes still depend on the encoder's version, so the test
    // compares two runs rather than a committed file.)
    for (mode, ext) in [
        ("lsb", "webp"),
        ("robust", "webp"),
        ("meta", "webp"),
        ("robust", "avif"),
        ("meta", "avif"),
    ] {
        let (one, two) = (format!("one-{mode}.{ext}"), format!("two-{mode}.{ext}"));
        for name in [&one, &two] {
            ok(&run(
                d,
                &[
                    "hide",
                    "cover.png",
                    "-o",
                    name,
                    "-m",
                    mode,
                    "-c",
                    "none",
                    "-t",
                    "same every time",
                ],
            ));
        }
        assert_eq!(
            std::fs::read(d.join(&one)).unwrap(),
            std::fs::read(d.join(&two)).unwrap(),
            "{mode} {ext}"
        );
    }
    // With a cipher, a fresh salt and nonce make every run different, and
    // both still read back.
    for name in ["x.webp", "y.webp"] {
        ok(&run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                name,
                "-t",
                "same note",
                "-p",
                "pw",
                "--kdf",
                "light",
            ],
        ));
        assert_eq!(text(&revealed(d, name, Some("pw"))), "same note");
    }
    assert_ne!(
        std::fs::read(d.join("x.webp")).unwrap(),
        std::fs::read(d.join("y.webp")).unwrap()
    );
    // A different password places the same note differently.
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-o",
            "p1.webp",
            "-c",
            "none",
            "-t",
            "same",
            "-p",
            "one",
        ],
    ));
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-o",
            "p2.webp",
            "-c",
            "none",
            "-t",
            "same",
            "-p",
            "two",
        ],
    ));
    assert_ne!(
        std::fs::read(d.join("p1.webp")).unwrap(),
        std::fs::read(d.join("p2.webp")).unwrap()
    );
}

#[test]
fn meta_mode_leaves_an_existing_image_byte_for_byte_inside_the_output() {
    let dir = workdir();
    let d = dir.path();
    // First make a WebP and an AVIF to use as covers.
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-o",
            "base.webp",
            "-m",
            "meta",
            "-c",
            "none",
            "-t",
            "first",
        ],
    ));
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-o",
            "base.avif",
            "-m",
            "meta",
            "-c",
            "none",
            "-t",
            "first",
        ],
    ));
    for (cover, out, format) in [
        ("base.webp", "next.webp", ImageFormat::WebP),
        ("base.avif", "next.avif", ImageFormat::Avif),
    ] {
        let json = text(
            &ok(&run(
                d,
                &[
                    "hide", cover, "-o", out, "-m", "meta", "-c", "none", "-t", "second", "--json",
                ],
            ))
            .stdout,
        );
        assert_eq!(field(&json, "reencoded"), "false", "{json}");
        // Same pixels as the cover it was given, and the newer note wins.
        let (before, after) = (
            decode_as(&d.join(cover), format, COVER_SIZE),
            decode_as(&d.join(out), format, COVER_SIZE),
        );
        assert_eq!(max_difference(&before, &after), 0, "{out}");
        assert_eq!(text(&revealed(d, out, None)), "second");
    }
}

#[test]
fn avif_defaults_to_the_robust_mode() {
    let dir = workdir();
    let out = run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "--format",
            "avif",
            "-t",
            "x",
            "-p",
            "pw",
            "--kdf",
            "light",
            "--json",
        ],
    );
    let json = text(&ok(&out).stdout);
    assert_eq!(field(&json, "output"), "cover.avif");
    assert_eq!(
        (
            field(&json, "format").as_str(),
            field(&json, "mode").as_str()
        ),
        ("avif", "robust")
    );
    assert_eq!(
        (
            field(&json, "quality").as_str(),
            field(&json, "strength").as_str()
        ),
        ("90", "1")
    );
    assert_eq!(field(&json, "escalated"), "false");
    check_image(
        dir.path(),
        "cover.avif",
        ImageFormat::Avif,
        Fidelity::Lossy(8.0),
    );
}

#[test]
fn a_file_note_is_saved_under_its_own_name() {
    let dir = workdir();
    let d = dir.path();
    let payload = noise(3000);
    std::fs::write(d.join("plans.bin"), &payload).unwrap();
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-f",
            "plans.bin",
            "-p",
            "pw",
            "--kdf",
            "light",
        ],
    ));
    check_image(d, "cover-copy.png", ImageFormat::Png, Fidelity::Within(1));
    std::fs::remove_file(d.join("plans.bin")).unwrap();

    let out = run(d, &["reveal", "cover-copy.png", "-p", "pw"]);
    ok(&out);
    assert!(out.stdout.is_empty());
    let report = text(&out.stderr);
    assert!(
        report.contains("It is a file: plans.bin (3000 bytes)"),
        "{report}"
    );
    assert!(
        report.contains("Saved 3000 bytes to ./plans.bin"),
        "{report}"
    );
    assert_eq!(std::fs::read(d.join("plans.bin")).unwrap(), payload);

    // Again: refuses to clobber, then obeys --force, -o and "-o -".
    fails(
        &run(d, &["reveal", "cover-copy.png", "-p", "pw"]),
        "already exists",
    );
    ok(&run(
        d,
        &["reveal", "cover-copy.png", "-p", "pw", "--force"],
    ));
    ok(&run(
        d,
        &[
            "reveal",
            "cover-copy.png",
            "-p",
            "pw",
            "-o",
            "elsewhere.bin",
        ],
    ));
    assert_eq!(std::fs::read(d.join("elsewhere.bin")).unwrap(), payload);
    let out = run(d, &["reveal", "cover-copy.png", "-p", "pw", "-o", "-"]);
    assert_eq!(ok(&out).stdout, payload);
    // JSON saves a file note and says where.
    let json = text(
        &ok(&run(
            d,
            &["reveal", "cover-copy.png", "-p", "pw", "--json", "--force"],
        ))
        .stdout,
    );
    assert_eq!(
        (field(&json, "kind").as_str(), field(&json, "name").as_str()),
        ("file", "plans.bin")
    );
    assert_eq!(field(&json, "saved"), "./plans.bin");
}

#[test]
fn the_note_can_come_from_stdin() {
    let dir = workdir();
    ok(&run_with(
        dir.path(),
        &["hide", "cover.png", "-c", "none"],
        Some(b"piped in\nsecond line\n"),
        &[],
    ));
    check_image(
        dir.path(),
        "cover-copy.png",
        ImageFormat::Png,
        Fidelity::Within(1),
    );
    assert_eq!(
        text(&revealed(dir.path(), "cover-copy.png", None)),
        "piped in\nsecond line\n"
    );
}

// --- passwords ----------------------------------------------------------------

#[test]
fn passwords_come_from_the_environment_or_a_file() {
    let dir = workdir();
    let env = [("KATYDID_PASSWORD", "from-env")];
    ok(&run_with(
        dir.path(),
        &["hide", "cover.png", "-t", "env", "--kdf", "light"],
        None,
        &env,
    ));
    let out = run_with(dir.path(), &["reveal", "cover-copy.png"], None, &env);
    assert_eq!(text(&ok(&out).stdout), "env");

    // The file's first line is the password; the newline is not part of it.
    std::fs::write(dir.path().join("pw.txt"), "from-env\nignored\n").unwrap();
    let out = run(
        dir.path(),
        &["reveal", "cover-copy.png", "--password-file", "pw.txt"],
    );
    assert_eq!(text(&ok(&out).stdout), "env");
    fails(
        &run(
            dir.path(),
            &["reveal", "cover-copy.png", "--password-file", "missing.txt"],
        ),
        "missing.txt",
    );
}

#[test]
fn the_password_never_appears_in_help_or_output() {
    let dir = workdir();
    let env = [("KATYDID_PASSWORD", "sekrit-value")];
    let out = run_with(dir.path(), &["hide", "--help"], None, &env);
    assert!(!text(&out.stdout).contains("sekrit-value"));
    for json in [&[][..], &["--json"]] {
        let mut args = vec!["hide", "cover.png", "-t", "x", "--kdf", "light", "--force"];
        args.extend_from_slice(json);
        let out = run_with(dir.path(), &args, None, &env);
        ok(&out);
        assert!(
            !text(&out.stdout).contains("sekrit-value")
                && !text(&out.stderr).contains("sekrit-value")
        );
    }
}

#[test]
fn wrong_or_missing_passwords_find_nothing() {
    let dir = workdir();
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "x",
            "-p",
            "right",
            "--kdf",
            "light",
        ],
    ));
    fails(
        &run(dir.path(), &["reveal", "cover-copy.png", "-p", "wrong"]),
        "no hidden note found",
    );
    fails(
        &run(dir.path(), &["reveal", "cover-copy.png"]),
        "no hidden note found",
    );
    fails(
        &run(dir.path(), &["reveal", "cover-copy.png", "--no-password"]),
        "no hidden note found",
    );
    fails(
        &run(dir.path(), &["reveal", "cover.png", "-p", "right"]),
        "no hidden note found",
    );
}

#[test]
fn an_encrypting_hide_without_a_password_is_refused_not_prompted() {
    // stdin is not a terminal here, so there is nobody to ask.
    let dir = workdir();
    fails(
        &run(dir.path(), &["hide", "cover.png", "-t", "x"]),
        "needs a password",
    );
    fails(
        &run(
            dir.path(),
            &["hide", "cover.png", "-t", "x", "--no-password"],
        ),
        "needs a password",
    );
    assert!(
        !dir.path().join("cover-copy.png").exists(),
        "a refused hide writes nothing"
    );
}

// --- safety rules -------------------------------------------------------------

#[test]
fn outputs_are_not_overwritten_without_force() {
    let dir = workdir();
    let d = dir.path();
    let args = ["hide", "cover.png", "-t", "x", "-c", "none"];
    ok(&run(d, &args));
    let first = std::fs::read(d.join("cover-copy.png")).unwrap();
    fails(&run(d, &args), "cover-copy.png already exists");
    assert_eq!(
        std::fs::read(d.join("cover-copy.png")).unwrap(),
        first,
        "the refused run left the file alone"
    );
    ok(&run(
        d,
        &["hide", "cover.png", "-t", "y", "-c", "none", "--force"],
    ));
    assert_eq!(text(&revealed(d, "cover-copy.png", None)), "y");

    // The default output is always a new name, never the cover itself.
    ok(&run(
        d,
        &["hide", "cover-copy.png", "-t", "z", "-c", "none"],
    ));
    assert!(d.join("cover-copy-copy.png").exists());
    let cover = std::fs::read(d.join("cover-copy.png")).unwrap();
    fails(
        &run(
            d,
            &[
                "hide",
                "cover-copy.png",
                "-o",
                "cover-copy.png",
                "-t",
                "z",
                "-c",
                "none",
                "--force",
            ],
        ),
        "overwrite the cover",
    );
    assert_eq!(std::fs::read(d.join("cover-copy.png")).unwrap(), cover);
}

#[test]
fn a_failed_hide_leaves_no_file_and_no_temporary_behind() {
    let dir = workdir();
    let d = dir.path();
    let listing = || {
        let mut names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    std::fs::write(d.join("big.bin"), noise(200_000)).unwrap();
    let before = listing();
    // Too big for the cover; a missing cover; an output directory that does
    // not exist; an unsupported pair.
    fails(
        &run(d, &["hide", "cover.png", "-f", "big.bin", "-c", "none"]),
        "note too large",
    );
    fails(
        &run(d, &["hide", "nope.png", "-t", "x", "-c", "none"]),
        "nope.png",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                "no/such/dir/out.webp",
                "-t",
                "x",
                "-c",
                "none",
            ],
        ),
        "out.webp",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                "x.avif",
                "-m",
                "lsb",
                "-t",
                "x",
                "-c",
                "none",
            ],
        ),
        "AVIF cannot be written losslessly",
    );
    assert_eq!(
        listing(),
        before,
        "nothing was created, not even a temporary file"
    );

    // And a success leaves exactly the one output.
    ok(&run(d, &["hide", "cover.png", "-t", "x", "-c", "none"]));
    let mut after = before.clone();
    after.push("cover-copy.png".into());
    after.sort();
    assert_eq!(listing(), after);
}

#[test]
fn bad_combinations_are_explained() {
    let dir = workdir();
    let d = dir.path();
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                "x.webp",
                "--format",
                "avif",
                "-t",
                "x",
                "-c",
                "none",
            ],
        ),
        "disagrees",
    );
    fails(
        &run(
            d,
            &["hide", "cover.png", "-o", "x.gif", "-t", "x", "-c", "none"],
        ),
        "must end in one of .webp, .avif, .png, .jpg, .tiff, .jxl",
    );
    fails(
        &run(
            d,
            &["hide", "cover.png", "-t", "x", "-c", "none", "--bits", "5"],
        ),
        "LSB bits",
    );
    fails(
        &run(
            d,
            &["hide", "cover.png", "-t", "x", "-c", "none", "-q", "0"],
        ),
        "quality",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-t",
                "x",
                "-c",
                "none",
                "--format",
                "webp",
                "-m",
                "robust",
                "--strength",
                "9",
            ],
        ),
        "strength",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-t",
                "x",
                "-p",
                "pw",
                "--kdf-memory",
                "2000",
            ],
        ),
        "argon2id cost out of range",
    );
    fails(
        &run(
            d,
            &[
                "hide",
                "cover.png",
                "-t",
                "x",
                "-p",
                "pw",
                "--kdf-memory",
                "9999999",
            ],
        ),
        "too large",
    );
    fails(&run(d, &["inspect", "nope.png"]), "nope.png");
    std::fs::write(d.join("junk.webp"), b"not an image").unwrap();
    fails(&run(d, &["reveal", "junk.webp"]), "image error");

    // Argument errors are clap's: exit code 2 and a usage hint.
    for args in [
        &["hide", "cover.png", "-c", "rot13"][..],
        &["hide", "cover.png", "-m", "invisible"],
        &["hide", "cover.png", "-t", "a", "-f", "b"],
        &["hide", "cover.png", "-t", "x", "--compress", "lzma"],
        // There is no try-them-all mode.
        &["hide", "cover.png", "-t", "x", "--compress", "auto"],
        &["hide", "cover.png", "-t", "x", "--type", "json"],
        &["hide"],
        &["frobnicate"],
    ] {
        let out = run(d, args);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
}

#[test]
fn a_note_too_big_for_the_cover_reports_both_sizes() {
    let dir = workdir();
    std::fs::write(dir.path().join("big.bin"), noise(200_000)).unwrap();
    let out = run(
        dir.path(),
        &["hide", "cover.png", "-f", "big.bin", "-c", "none"],
    );
    fails(&out, "note too large for this cover");
    assert!(
        text(&out.stderr).contains("cover holds 28800"),
        "{}",
        text(&out.stderr)
    );
    // ...and the container mode takes it, without touching a pixel.
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-f",
            "big.bin",
            "-c",
            "none",
            "-m",
            "meta",
        ],
    ));
    check_image(
        dir.path(),
        "cover-copy.png",
        ImageFormat::Png,
        Fidelity::Identical,
    );
    std::fs::remove_file(dir.path().join("big.bin")).unwrap();
    ok(&run(dir.path(), &["reveal", "cover-copy.png"]));
    assert_eq!(
        std::fs::read(dir.path().join("big.bin")).unwrap(),
        noise(200_000)
    );
}

// --- options ------------------------------------------------------------------

#[test]
fn custom_argon2id_cost_needs_no_flag_to_read_back() {
    let dir = workdir();
    for cipher in ["aes", "foxtrot", "dorado"] {
        ok(&run(
            dir.path(),
            &[
                "hide",
                "cover.png",
                "-t",
                "tuned",
                "-p",
                "pw",
                "-c",
                cipher,
                "--kdf-memory",
                "12",
                "--kdf-time",
                "1",
                "--force",
            ],
        ));
        assert_eq!(
            text(&revealed(dir.path(), "cover-copy.png", Some("pw"))),
            "tuned",
            "{cipher}"
        );
    }
}

#[test]
fn escalation_is_reported_and_the_image_still_holds_the_note() {
    let dir = workdir();
    let d = dir.path();
    let args = [
        "hide",
        "cover.png",
        "-o",
        "s.webp",
        "-m",
        "robust",
        "-q",
        "50",
        "-t",
        "x",
        "-c",
        "none",
    ];
    let report = text(&ok(&run(d, &args)).stderr);
    assert!(
        report.contains("Written at quality 50, strength 2"),
        "{report}"
    );
    assert!(
        report.contains("Quality or strength was raised so the note survives encoding."),
        "{report}"
    );
    check_image(d, "s.webp", ImageFormat::WebP, Fidelity::Lossy(12.0));
    assert_eq!(text(&revealed(d, "s.webp", None)), "x");

    let json = text(
        &ok(&run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                "s.webp",
                "-m",
                "robust",
                "-q",
                "50",
                "-t",
                "x",
                "-c",
                "none",
                "--force",
                "--json",
            ],
        ))
        .stdout,
    );
    assert_eq!(field(&json, "escalated"), "true");
    assert_eq!(field(&json, "strength"), "2");
}

#[test]
fn compression_is_chosen_reported_and_read_back() {
    let dir = workdir();
    let d = dir.path();
    let prose = prose();
    std::fs::write(d.join("prose.txt"), &prose).unwrap();

    let mut embedded = std::collections::BTreeMap::new();
    for choice in ["default", "none", "deflate", "zstd", "brotli"] {
        let args = [
            "hide",
            "cover.png",
            "-f",
            "prose.txt",
            "-c",
            "none",
            "--compress",
            choice,
            "--force",
            "--json",
        ];
        let json = text(&ok(&run(d, &args)).stdout);
        assert_eq!(
            field(&json, "note_bytes"),
            prose.len().to_string(),
            "{choice}"
        );
        let used = field(&json, "compression");
        if choice == "default" {
            // Reported as the algorithm it ran, not as "default".
            assert_eq!(used, "brotli");
        } else {
            assert_eq!(used, choice, "an explicit choice is used as asked");
        }
        embedded.insert(
            choice,
            field(&json, "embedded_bytes").parse::<usize>().unwrap(),
        );
        check_image(d, "cover-copy.png", ImageFormat::Png, Fidelity::Within(1));

        // Reveal needs no flag, says what it found, and restores the file.
        std::fs::remove_file(d.join("prose.txt")).unwrap();
        let json = text(&ok(&run(d, &["reveal", "cover-copy.png", "--json"])).stdout);
        assert_eq!(field(&json, "compression"), used);
        assert_eq!(
            std::fs::read_to_string(d.join("prose.txt")).unwrap(),
            prose,
            "{choice}"
        );
    }
    // The default is one pass of Brotli: the same result as naming it.
    assert_eq!(embedded["default"], embedded["brotli"], "{embedded:?}");
    assert!(embedded["none"] > 4 * embedded["default"], "{embedded:?}");
}

#[test]
fn the_report_says_what_compression_did() {
    let dir = workdir();
    let d = dir.path();
    let out = run(
        d,
        &[
            "hide",
            "cover.png",
            "-t",
            &prose(),
            "-c",
            "none",
            "--compress",
            "brotli",
        ],
    );
    let report = text(&ok(&out).stderr);
    assert!(
        report.contains("Note: plain text (text/plain), 2120 bytes, ")
            && report.contains(" after Brotli (")
            && report.contains("% smaller)"),
        "{report}"
    );
    let out = run(
        d,
        &[
            "hide",
            "cover.png",
            "-t",
            "hi",
            "-c",
            "none",
            "--compress",
            "none",
            "--force",
        ],
    );
    assert!(text(&ok(&out).stderr)
        .contains("Note: plain text (text/plain), 2 bytes, stored uncompressed"));
    // Asked for an algorithm that cannot help: done as asked, cost shown.
    let out = run(
        d,
        &[
            "hide",
            "cover.png",
            "-t",
            "hi",
            "-c",
            "none",
            "--compress",
            "zstd",
            "--force",
        ],
    );
    let report = text(&ok(&out).stderr);
    assert!(
        report.contains("after Zstandard (") && report.contains("bytes larger)"),
        "{report}"
    );
    let out = run(d, &["reveal", "cover-copy.png"]);
    assert!(
        text(&ok(&out).stderr).contains("compressed with Zstandard"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn the_note_type_is_detected_stated_reported_and_used_for_the_file_name() {
    let dir = workdir();
    let d = dir.path();
    let hide = |args: &[&str]| {
        let mut all = vec!["hide", "cover.png", "-c", "none", "--force", "--json"];
        all.extend_from_slice(args);
        field(&text(&ok(&run(d, &all)).stdout), "type")
    };

    // Detected from the text itself.
    assert_eq!(hide(&["-t", r#"{"to":"oak","at":12}"#]), "application/json");
    let json = text(&ok(&run(d, &["reveal", "cover-copy.png", "--json"])).stdout);
    assert_eq!(field(&json, "type"), "application/json");
    let out = run(d, &["reveal", "cover-copy.png"]);
    assert!(
        text(&ok(&out).stderr).contains("JSON (application/json), stored uncompressed"),
        "{}",
        text(&out.stderr)
    );
    // Saved without a name, a text note takes its type's extension.
    ok(&run(d, &["reveal", "cover-copy.png", "-o", "kept.json"]));
    assert_eq!(
        std::fs::read_to_string(d.join("kept.json")).unwrap(),
        r#"{"to":"oak","at":12}"#
    );

    // Detected from a file: signature first, then its name. (Only the
    // signature matters; a whole image would not fit in the cover.)
    std::fs::write(d.join("tiny.png"), b"\x89PNG\r\n\x1a\n and then some bytes").unwrap();
    assert_eq!(hide(&["-f", "tiny.png"]), "image/png");
    std::fs::write(d.join("plans.md"), "# Plans\n").unwrap();
    assert_eq!(hide(&["-f", "plans.md"]), "text/markdown");

    // Stated: used as given, known or not, and it round-trips.
    assert_eq!(
        hide(&["-t", "a: 1", "--type", "application/yaml"]),
        "application/yaml"
    );
    assert_eq!(
        hide(&["-t", "x", "--type", "Application/X-Ledger"]),
        "application/x-ledger"
    );
    let json = text(&ok(&run(d, &["reveal", "cover-copy.png", "--json"])).stdout);
    assert_eq!(field(&json, "type"), "application/x-ledger");

    let out = run(
        d,
        &[
            "hide",
            "cover.png",
            "-c",
            "none",
            "-t",
            "x",
            "--type",
            "json",
        ],
    );
    assert!(
        text(&out.stderr).contains("is not a media type"),
        "{}",
        text(&out.stderr)
    );
}

// --- removing a note ----------------------------------------------------------

#[test]
fn remove_writes_a_clean_copy_by_default_and_leaves_the_original() {
    let dir = workdir();
    let d = dir.path();
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-t",
            "to be removed",
            "-p",
            "pw",
            "--kdf",
            "light",
        ],
    ));
    let original = std::fs::read(d.join("cover-copy.png")).unwrap();

    let out = run(d, &["remove", "cover-copy.png", "-p", "pw"]);
    ok(&out);
    assert!(out.stdout.is_empty());
    assert_eq!(
        text(&out.stderr),
        "Removed the note; saved a clean copy to cover-copy-clean.png\n\
         It was hidden in: Lossless (pixel LSB)\n\
         Only the bits that carried the note were changed.\n"
    );
    // The original still holds its note; the copy is a real WebP of the
    // cover's picture and holds nothing.
    assert_eq!(std::fs::read(d.join("cover-copy.png")).unwrap(), original);
    assert_eq!(
        text(&revealed(d, "cover-copy.png", Some("pw"))),
        "to be removed"
    );
    check_image(
        d,
        "cover-copy-clean.png",
        ImageFormat::Png,
        Fidelity::Within(1),
    );
    fails(
        &run(d, &["reveal", "cover-copy-clean.png", "-p", "pw"]),
        "no hidden note found",
    );
}

#[test]
fn remove_in_place_replaces_the_image_and_every_mode_comes_out_clean() {
    let dir = workdir();
    let d = dir.path();
    let cases: [(&str, &str, ImageFormat, Fidelity, &str); 11] = [
        (
            "j.tiff",
            "lsb",
            ImageFormat::Tiff,
            Fidelity::Within(1),
            "lsb",
        ),
        (
            "k.tiff",
            "meta",
            ImageFormat::Tiff,
            Fidelity::Identical,
            "meta",
        ),
        (
            "a.webp",
            "lsb",
            ImageFormat::WebP,
            Fidelity::Within(1),
            "lsb",
        ),
        (
            "b.webp",
            "robust",
            ImageFormat::WebP,
            Fidelity::Lossy(10.0),
            "robust",
        ),
        (
            "c.webp",
            "meta",
            ImageFormat::WebP,
            Fidelity::Identical,
            "meta",
        ),
        (
            "d.avif",
            "robust",
            ImageFormat::Avif,
            Fidelity::Lossy(10.0),
            "robust",
        ),
        (
            "e.avif",
            "meta",
            ImageFormat::Avif,
            Fidelity::Lossy(4.0),
            "meta",
        ),
        ("f.png", "lsb", ImageFormat::Png, Fidelity::Within(1), "lsb"),
        (
            "g.png",
            "meta",
            ImageFormat::Png,
            Fidelity::Identical,
            "meta",
        ),
        (
            "h.jpg",
            "robust",
            ImageFormat::Jpeg,
            Fidelity::Lossy(10.0),
            "robust",
        ),
        (
            "i.jpg",
            "meta",
            ImageFormat::Jpeg,
            Fidelity::Lossy(6.0),
            "meta",
        ),
    ];
    for (name, mode, format, fidelity, removed) in cases {
        ok(&run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                name,
                "-m",
                mode,
                "-t",
                "gone soon",
                "-p",
                "pw",
                "--kdf",
                "light",
            ],
        ));
        let json = text(
            &ok(&run(
                d,
                &["remove", name, "--in-place", "-p", "pw", "--json"],
            ))
            .stdout,
        );
        assert_eq!(field(&json, "in_place"), "true", "{json}");
        assert_eq!(field(&json, "removed"), removed, "{name}");
        assert_eq!(field(&json, "output"), name);
        // Lossy pixel removal re-encodes and says at what quality.
        assert_eq!(
            field(&json, "quality") != "null",
            mode == "robust",
            "{json}"
        );
        // Still a real image of the right format, still the cover's picture,
        // and nothing in it.
        check_image(d, name, format, fidelity);
        fails(
            &run(d, &["reveal", name, "-p", "pw"]),
            "no hidden note found",
        );
        assert!(
            !d.join(name.replace('.', "-clean.")).exists(),
            "in place writes no copy"
        );
    }
}

#[test]
fn remove_refuses_rather_than_guessing() {
    let dir = workdir();
    let d = dir.path();
    ok(&run(
        d,
        &["hide", "cover.png", "-t", "x", "-p", "pw", "--kdf", "light"],
    ));
    let original = std::fs::read(d.join("cover-copy.png")).unwrap();
    let listing = || {
        let mut names: Vec<String> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = listing();

    // The wrong password, in place: the file must come through untouched.
    fails(
        &run(
            d,
            &["remove", "cover-copy.png", "--in-place", "-p", "wrong"],
        ),
        "no hidden note found",
    );
    fails(
        &run(d, &["remove", "cover-copy.png", "--in-place"]),
        "no hidden note found",
    );
    // An image with no note; a copy named as another format; the original
    // named as the copy; a missing image.
    fails(
        &run(d, &["remove", "cover.png", "-p", "pw"]),
        "no hidden note found",
    );
    fails(
        &run(
            d,
            &["remove", "cover-copy.png", "-o", "out.avif", "-p", "pw"],
        ),
        "must end in .png, like the image",
    );
    fails(
        &run(
            d,
            &[
                "remove",
                "cover-copy.png",
                "-o",
                "cover-copy.png",
                "-p",
                "pw",
            ],
        ),
        "overwrite the original",
    );
    fails(&run(d, &["remove", "nope.webp", "-p", "pw"]), "nope.webp");
    assert_eq!(std::fs::read(d.join("cover-copy.png")).unwrap(), original);
    assert_eq!(listing(), before, "no failure wrote anything");

    // A copy does not clobber an existing file without --force.
    std::fs::write(d.join("taken.png"), b"precious").unwrap();
    fails(
        &run(
            d,
            &["remove", "cover-copy.png", "-o", "taken.png", "-p", "pw"],
        ),
        "already exists",
    );
    assert_eq!(std::fs::read(d.join("taken.png")).unwrap(), b"precious");
    ok(&run(
        d,
        &[
            "remove",
            "cover-copy.png",
            "-o",
            "taken.png",
            "-p",
            "pw",
            "--force",
        ],
    ));
    check_image(d, "taken.png", ImageFormat::Png, Fidelity::Within(1));

    // --out and --in-place together is a usage error.
    let out = run(
        d,
        &["remove", "cover-copy.png", "-o", "x.webp", "--in-place"],
    );
    assert_eq!(out.status.code(), Some(2));
}

// --- JPEG XL, with and without libjxl ------------------------------------------

/// Points katydid at a libjxl that is not there, which is what a machine
/// without the library looks like.
const NO_LIBJXL: [(&str, &str); 1] = [("KATYDID_LIBJXL", "/nonexistent/libjxl")];

#[test]
fn without_libjxl_jpeg_xl_is_read_but_not_written_and_everything_else_works() {
    let dir = workdir();
    let d = dir.path();
    let off = |args: &[&str]| run_with(d, args, None, &NO_LIBJXL);

    // It says so, and why.
    let list = text(&ok(&off(&["list"])).stdout);
    let jxl_line = list
        .lines()
        .find(|l| l.trim_start().starts_with("jxl"))
        .expect(&list);
    assert!(
        jxl_line.contains("modes: meta") && !jxl_line.contains("lsb"),
        "{jxl_line}"
    );
    assert!(
        list.contains("JPEG XL can be read here but not written"),
        "{list}"
    );
    assert!(list.contains("KATYDID_LIBJXL"), "{list}");

    // Writing one is refused with that reason, and nothing is written.
    for mode in ["lsb", "robust", "meta"] {
        let out = off(&[
            "hide",
            "cover.png",
            "-o",
            "x.jxl",
            "-m",
            mode,
            "-t",
            "x",
            "-c",
            "none",
        ]);
        fails(&out, "JPEG XL can be read here but not written");
        assert!(text(&out.stderr).contains("libjxl"));
    }
    assert!(!d.join("x.jxl").exists());

    // The other formats are untouched by the missing library.
    ok(&off(&[
        "hide",
        "cover.png",
        "-t",
        "still works",
        "-c",
        "none",
    ]));
    assert_eq!(
        text(&ok(&off(&["reveal", "cover-copy.png"])).stdout),
        "still works"
    );

    // An existing JPEG XL is still a cover, still takes a note in its
    // container, and still gives it back and gives it up.
    let picture = pixels(COVER_SIZE.0, COVER_SIZE.1);
    std::fs::write(d.join("photo.jxl"), katydid_fixtures::jxl(&picture)).unwrap();
    let inspect = text(&ok(&off(&["inspect", "photo.jxl"])).stdout);
    assert!(inspect.starts_with("JPEG XL  320 x 240"), "{inspect}");
    ok(&off(&[
        "hide",
        "photo.jxl",
        "-o",
        "from-jxl.png",
        "-t",
        "jxl cover",
        "-c",
        "none",
    ]));
    assert_eq!(
        text(&ok(&off(&["reveal", "from-jxl.png"])).stdout),
        "jxl cover"
    );

    ok(&off(&[
        "hide",
        "photo.jxl",
        "-o",
        "noted.jxl",
        "-m",
        "meta",
        "-t",
        "in the container",
        "-c",
        "none",
    ]));
    assert_eq!(
        katydid_fixtures::decode_jxl(&d.join("noted.jxl"), COVER_SIZE),
        picture
    );
    assert_eq!(
        text(&ok(&off(&["reveal", "noted.jxl"])).stdout),
        "in the container"
    );
    ok(&off(&["remove", "noted.jxl", "--in-place"]));
    assert_eq!(
        katydid_fixtures::decode_jxl(&d.join("noted.jxl"), COVER_SIZE),
        picture
    );
    fails(&off(&["reveal", "noted.jxl"]), "no hidden note found");
}

/// A library that loads but is not libjxl is refused by name, not trusted.
#[cfg(target_os = "macos")]
#[test]
fn a_library_that_is_not_libjxl_is_refused() {
    let dir = workdir();
    let d = dir.path();
    let env = [("KATYDID_LIBJXL", "/usr/lib/libSystem.B.dylib")];
    let list = text(&ok(&run_with(d, &["list"], None, &env)).stdout);
    assert!(list.contains("it has no JxlEncoderVersion"), "{list}");
    let out = run_with(
        d,
        &["hide", "cover.png", "-o", "x.jxl", "-t", "x", "-c", "none"],
        None,
        &env,
    );
    fails(&out, "JPEG XL can be read here but not written");
    assert!(!d.join("x.jxl").exists());
}

#[test]
fn with_libjxl_every_mode_writes_a_real_jpeg_xl() {
    let dir = workdir();
    let d = dir.path();
    let list = text(&ok(&run(d, &["list"])).stdout);
    if list.contains("JPEG XL can be read here but not written") {
        eprintln!("skipping: libjxl is not installed on this machine");
        return;
    }
    let jxl_line = list
        .lines()
        .find(|l| l.trim_start().starts_with("jxl"))
        .unwrap();
    assert!(jxl_line.contains("modes: lsb, robust, meta"), "{jxl_line}");
    // With no mode given, a format that can be lossless defaults to it.
    ok(&run(
        d,
        &[
            "hide",
            "cover.png",
            "-o",
            "default.jxl",
            "-t",
            "x",
            "-c",
            "none",
            "--json",
        ],
    ));
    let cover = pixels(COVER_SIZE.0, COVER_SIZE.1);
    for (name, mode) in [("a.jxl", "lsb"), ("b.jxl", "robust"), ("c.jxl", "meta")] {
        ok(&run(
            d,
            &[
                "hide",
                "cover.png",
                "-o",
                name,
                "-m",
                mode,
                "-t",
                "in a jpeg xl",
                "-c",
                "none",
            ],
        ));
        // A real JPEG XL of the cover's picture, by a decoder that is not
        // katydid's own path and not libjxl.
        let image = katydid_fixtures::decode_jxl(&d.join(name), COVER_SIZE);
        let (max, mean) = (
            max_difference(&cover, &image),
            mean_difference(&cover, &image),
        );
        match mode {
            "lsb" => assert!((1..=1).contains(&max), "{name}: moved by {max}"),
            "meta" => assert_eq!(max, 0, "{name}: the pixels changed"),
            _ => assert!(max > 1 && mean <= 8.0, "{name}: max {max}, mean {mean:.2}"),
        }
        assert_eq!(text(&ok(&run(d, &["reveal", name])).stdout), "in a jpeg xl");
        // The report names the format, and the library is listed as found.
        let json = text(
            &ok(&run(
                d,
                &[
                    "hide",
                    "cover.png",
                    "-o",
                    name,
                    "-m",
                    mode,
                    "-t",
                    "in a jpeg xl",
                    "-c",
                    "none",
                    "--force",
                    "--json",
                ],
            ))
            .stdout,
        );
        assert_eq!(field(&json, "format"), "jxl", "{json}");
        ok(&run(d, &["remove", name, "--in-place"]));
        katydid_fixtures::decode_jxl(&d.join(name), COVER_SIZE);
        fails(&run(d, &["reveal", name]), "no hidden note found");
    }
}

// --- the decode deadline --------------------------------------------------------

#[test]
fn an_image_that_hangs_its_decoder_is_given_up_on() {
    let dir = workdir();
    let d = dir.path();
    // A real AVIF, with the first byte of its image data zeroed: the AVIF
    // decoder never gets past it.
    ok(&run(
        d,
        &["hide", "cover.png", "-o", "a.avif", "-t", "x", "-c", "none"],
    ));
    let mut file = std::fs::read(d.join("a.avif")).unwrap();
    let mdat = file.windows(4).position(|w| w == b"mdat").unwrap();
    file[mdat + 4] = 0;
    std::fs::write(d.join("stuck.avif"), &file).unwrap();

    // By the flag, and by the environment variable.
    let started = std::time::Instant::now();
    let by_flag = run(d, &["--decode-timeout", "0.3", "inspect", "stuck.avif"]);
    let by_env = run_with(
        d,
        &["reveal", "stuck.avif"],
        None,
        &[("KATYDID_DECODE_TIMEOUT", "0.3")],
    );
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    for out in [&by_flag, &by_env] {
        assert_eq!(out.status.code(), Some(1), "{}", text(&out.stderr));
        assert!(out.stdout.is_empty());
    }
    // Good images are unaffected, and a bad value is a usage error.
    ok(&run(
        d,
        &["--decode-timeout", "0.3", "inspect", "cover.png"],
    ));
    ok(&run(d, &["inspect", "cover.png", "--decode-timeout", "0"]));
    assert_eq!(
        run(d, &["--decode-timeout", "soon", "list"]).status.code(),
        Some(2)
    );
}

// --- the other commands -------------------------------------------------------

#[test]
fn reveal_json_carries_the_text_and_escapes_it() {
    let dir = workdir();
    ok(&run(
        dir.path(),
        &[
            "hide",
            "cover.png",
            "-t",
            "say \"hi\"\n\ttab\\",
            "-c",
            "none",
        ],
    ));
    let out = run(dir.path(), &["reveal", "cover-copy.png", "--json"]);
    assert_eq!(
        text(&ok(&out).stdout).trim_end(),
        r#"{"mode":"lsb","cipher":"none","compression":"none","type":"text/plain","bytes":14,"kind":"text","text":"say \"hi\"\n\ttab\\"}"#
    );
    assert!(out.stderr.is_empty(), "JSON mode prints nothing else");
    assert!(
        !dir.path().join("note.txt").exists(),
        "a text note is carried in the JSON, not saved"
    );
}

#[test]
fn inspect_reports_size_and_capacity() {
    let dir = workdir();
    let out = run(dir.path(), &["inspect", "cover.png"]);
    let human = text(&ok(&out).stdout);
    assert!(human.starts_with("PNG  320 x 240\n"), "{human}");
    assert!(
        human.contains("Lossless, 1 bit(s) per sample")
            && human.contains("28800")
            && human.contains("unlimited"),
        "{human}"
    );
    assert!(
        human.contains("Framing and encryption add 73 to 247 bytes"),
        "{human}"
    );

    let out = run(dir.path(), &["inspect", "cover.png", "--json"]);
    let json = text(&ok(&out).stdout);
    assert!(
        json.starts_with(r#"{"format":"PNG","width":320,"height":240,"has_alpha":false,"lsb_bytes":[28800,57600],"robust_bytes":["#),
        "{json}"
    );
}

#[test]
fn list_names_everything_the_parsers_accept() {
    let dir = workdir();
    let listing = text(&ok(&run(dir.path(), &["list"])).stdout);
    for word in [
        "webp",
        "avif",
        "lsb",
        "robust",
        "meta",
        "aes-256-gcm",
        "xchacha20-poly1305",
        "chacha20-poly1305",
        "threefish-256",
        "threefish-512",
        "threefish-1024",
        "foxtrot",
        "dorado",
        "Argon2id",
        "light",
        "standard",
        "strong",
        "default",
        "deflate",
        "zstd",
        "brotli",
        "Zstandard",
    ] {
        assert!(listing.contains(word), "missing {word}");
    }
    assert!(
        listing.contains("avif                  modes: robust, meta"),
        "{listing}"
    );
}

#[test]
fn help_and_version_work() {
    let dir = workdir();
    let help = text(&ok(&run(dir.path(), &["--help"])).stdout);
    for word in [
        "hide",
        "reveal",
        "remove",
        "inspect",
        "list",
        "tui",
        "Examples:",
    ] {
        assert!(help.contains(word), "missing {word}");
    }
    assert!(text(&ok(&run(dir.path(), &["--version"])).stdout).starts_with("katydid "));
}
