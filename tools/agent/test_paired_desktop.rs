#[path = "../../src/agent/process_job.rs"]
pub mod fixture_job;
mod agent {
    pub use crate::fixture_job as process_job;
}
// Standalone fixture only. The portable product has no command-line hand-off.
fn main() {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--check-registered" {
        assert!(available());
        let binding = registration().unwrap().unwrap();
        let entry = parse(&binding).unwrap();
        assert_eq!(
            dispatch(entry.id, Ok(Some(binding.clone())), |verified| {
                checked_adapter(&adapter_directory().unwrap(), verified, |_| true)
            }),
            "opened"
        );
        println!("Registered adapter verified. No launch requested.");
        return;
    }
    if args.len() == 1 && args[0] == "--open-registered" {
        // Opt-in physical acceptance. Never run from automated or public CI tests.
        unsafe {
            fixture_job::create().unwrap();
        }
        assert_eq!(open(""), "opened");
        println!("Windows accepted the preconfigured desktop adapter.");
        return;
    }
    assert_eq!(args.len(), 1);
    let folder = PathBuf::from(&args[0]);
    assert!(folder.is_dir() && folder.file_name().unwrap() == "fixture");
    let file = folder.join(ADAPTER);
    let mut synthetic = b"MZ".to_vec();
    synthetic.resize(80, 0);
    std::fs::write(&file, &synthetic).unwrap();
    let sha = format!("{:x}", Sha256::digest(&synthetic));
    let raw = format!("v1|123456789|{sha}");
    let profile = || Ok(Some(raw.clone()));
    let verified = |b: &Binding| {
        checked_adapter(&folder, b, |name| {
            assert_eq!(name, file);
            assert!(OpenOptions::new().write(true).open(name).is_err());
            true
        })
    };
    let never = |_: &Binding| -> bool { panic!("Unexpected launch") };
    assert_eq!(dispatch("123456789", Ok(None), never), "unmatched");
    assert_eq!(dispatch("", Ok(None), never), "blocked");
    assert_eq!(dispatch("123456789", Err(()), never), "blocked");
    assert_eq!(dispatch("", profile(), verified), "opened");
    assert_eq!(dispatch("123456789", profile(), verified), "opened");
    assert_eq!(dispatch("123456789", profile(), |_| false), "blocked");
    for id in [
        "123456788",
        "1234567890",
        "123456789/r",
        "123456789\\",
        " 123 456 789 ",
        "１２３４５６７８９",
        "--help",
        "00123456789",
        "123456789@another",
    ] {
        assert_eq!(dispatch(id, profile(), never), "unmatched");
    }
    for file in [
        "..\\x.lnk",
        r"C:\a.lnk",
        r"\\host\share\x.lnk",
        "file.cmd.lnk",
        "test.url",
        "test.lnk:ads",
        "test.lnk ",
        "file|other.lnk",
        "a\0.lnk",
        "-a.lnk|",
        ".lnk",
    ] {
        let invalid = format!("v1|123456789|{sha}|{file}");
        assert_eq!(
            dispatch("123456789", Ok(Some(invalid.clone())), never),
            "blocked"
        );
        assert_eq!(dispatch("987654321", Ok(Some(invalid)), never), "unmatched");
    }
    assert_eq!(
        dispatch("", Ok(Some(raw.replace(&sha, "abc"))), never),
        "blocked"
    );
    assert_eq!(
        dispatch("987654321", Ok(Some("v1|bad".into())), never),
        "unmatched"
    );
    let extra = folder.with_file_name("link-test.exe");
    std::fs::hard_link(&file, &extra).unwrap();
    assert_eq!(dispatch("", profile(), verified), "blocked");
    std::fs::remove_file(extra).unwrap();
    let dll = folder.join("foreign.dll");
    std::fs::write(&dll, b"TEST").unwrap();
    assert_eq!(dispatch("", profile(), verified), "blocked");
    std::fs::remove_file(&dll).unwrap();
    synthetic[70] = 9;
    std::fs::write(&file, &synthetic).unwrap();
    assert_eq!(dispatch("", profile(), verified), "blocked");
    synthetic[0] = 0;
    std::fs::write(&file, &synthetic).unwrap();
    let renamed = raw.replace(&sha, &format!("{:x}", Sha256::digest(&synthetic)));
    assert_eq!(dispatch("", Ok(Some(renamed)), verified), "blocked");
    std::fs::remove_file(&file).unwrap();
    assert_eq!(dispatch("", profile(), verified), "blocked");
    println!("PASS: explicit launch, exact numeric match, ordinary peers, invalid names, local guards, sharing, links, header, tamper, missing file, failure.");
}
