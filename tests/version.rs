use std::process::Command;

#[test]
fn version_reports_the_cargo_version_without_a_terminal() {
    let expected = concat!(
        env!("CARGO_PKG_NAME"),
        " v",
        env!("CARGO_PKG_VERSION"),
        "\n"
    );
    for flag in ["--version", "-V"] {
        let output = Command::new(env!("CARGO_BIN_EXE_crossoff"))
            .arg(flag)
            .output()
            .expect("run crossoff");
        assert!(output.status.success());
        assert_eq!(output.stdout, expected.as_bytes());
        assert!(output.stderr.is_empty());
    }
}
