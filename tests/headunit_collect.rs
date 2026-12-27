//! The text that collects the report on a head unit, run here by a shell on made-up folders. It runs
//! as the most powerful user of somebody's car, so what it must not do is tested too.

use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn argamak(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_argamak"))
        .args(args)
        .output()
        .unwrap()
}

fn script() -> String {
    let output = argamak(&["--profile", "bmw-fg", "headunit", "collect"]);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(0), "{errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn put(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn folder(root: &Path, path: &str) {
    std::fs::create_dir_all(root.join(path)).unwrap();
}

/// A made-up head unit with everything there, and a folder with its `uname`.
struct Unit {
    dir: tempfile::TempDir,
}

impl Unit {
    fn new() -> Unit {
        let unit = Unit {
            dir: tempfile::tempdir().unwrap(),
        };
        let root = unit.root();
        put(
            &root,
            "proc/cpuinfo",
            "model name\t: ARMv7\nFeatures\t: half vfp neon vfpv3 tls\n",
        );
        put(&root, "proc/sys/kernel/osrelease", "3.12.25\n");
        put(
            &root,
            "proc/mounts",
            "rootfs / rootfs rw 0 0\n/dev/x / ext4 ro,noatime 0 0\n",
        );
        folder(&root, "sys/class/net/wlan0");
        folder(&root, "sys/bus/usb/devices");
        folder(&root, "sys/bus/usb/drivers");
        folder(&root, "sys/module");
        put(&root, "dev/null", "");
        put(&root, "dev/i2c-0", "");
        put(&root, "dev/net/tun", "");
        put(&root, "lib/libc-2.15.so", "");
        put(&root, "etc/version", "18.11.1\nsecond line\n");
        put(&root, "etc/udev/rules.d/99-ipod.rules", "DO NOT PRINT ME\n");
        folder(&root, "var");
        unit.tool("uname", "echo armv7l");
        unit
    }

    fn root(&self) -> PathBuf {
        let root = self.dir.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn tool(&self, name: &str, does: &str) {
        let path = self.dir.path().join("bin").join(name);
        put(
            self.dir.path(),
            &format!("bin/{name}"),
            &format!("#!/bin/sh\n{does}\n"),
        );
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// The report, from every shell that is here. They have to agree.
    fn collect(&self) -> String {
        let bin = self.dir.path().join("bin");
        self.collect_with(&format!("{}:/bin:/usr/bin", bin.display()))
    }

    fn collect_with(&self, path: &str) -> String {
        let script_file = self.dir.path().join("collect.sh");
        std::fs::write(&script_file, script()).unwrap();
        let empty = self.dir.path().join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let shells = ["/bin/sh", "/bin/dash", "/bin/bash"];
        let mut reports = shells
            .iter()
            .filter(|s| Path::new(s).exists())
            .map(|shell| {
                let output = Command::new(shell)
                    .arg(&script_file)
                    .arg(self.root())
                    .env_clear()
                    .env("PATH", path)
                    .env("TMPDIR", &empty)
                    .current_dir(&empty)
                    .output()
                    .unwrap();
                let errors = String::from_utf8_lossy(&output.stderr);
                assert_eq!(output.status.code(), Some(0), "{shell}: {errors}");
                assert_eq!(errors, "", "{shell}");
                (shell, String::from_utf8(output.stdout).unwrap())
            });
        let (_, first) = reports.next().unwrap();
        for (shell, report) in reports {
            // The free space of the computer that runs the test moves.
            let still = |text: &str| -> Vec<String> {
                let lines = text.lines().filter(|line| !line.starts_with("free_"));
                lines.map(str::to_owned).collect()
            };
            assert_eq!(still(&report), still(&first), "{shell}");
        }
        assert_eq!(
            std::fs::read_dir(&empty).unwrap().count(),
            0,
            "a file was left"
        );
        first
    }
}

/// Status and value of each key.
fn records(report: &str) -> BTreeMap<String, (String, String)> {
    let mut lines: Vec<&str> = report.lines().collect();
    assert_eq!(lines.remove(0), "argamak-headunit-report 1", "{report}");
    let end = lines.pop().unwrap();
    assert_eq!(end, format!("end {}", lines.len()), "{report}");
    let record = |line: &&str| {
        let parts: Vec<&str> = line.split('\t').collect();
        assert_eq!(parts.len(), 3, "{line}");
        (
            parts[0].to_owned(),
            (parts[1].to_owned(), parts[2].to_owned()),
        )
    };
    let found: BTreeMap<_, _> = lines.iter().map(record).collect();
    assert_eq!(found.len(), 14, "{report}");
    found
}

fn expect(report: &str, key: &str, status: &str, value: &str) {
    let found = &records(report)[key];
    assert_eq!(
        (found.0.as_str(), found.1.as_str()),
        (status, value),
        "{key}: {report}"
    );
}

fn judged(report: &str) -> (Option<i32>, String) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("report.txt");
    std::fs::write(&file, report).unwrap();
    let file = file.to_str().unwrap();
    let args = ["--profile", "mini-f", "headunit", "check", file];
    let output = argamak(&[&args[..], &["--unit", "HU_ENTRYNAV2"]].concat());
    let both = [&output.stdout[..], &output.stderr[..]].concat();
    (
        output.status.code(),
        String::from_utf8_lossy(&both).into_owned(),
    )
}

/// Every file and folder with its rights, size, time of change and content.
fn listing(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(root)
        .unwrap()
        .map(Result::unwrap)
        .collect();
    entries.sort_by_key(std::fs::DirEntry::path);
    for entry in entries {
        let about = entry.metadata().unwrap();
        let content = match about.is_dir() {
            true => String::new(),
            false => std::fs::read_to_string(entry.path()).unwrap(),
        };
        found.push(format!(
            "{} {:o} {} {:?} {content}",
            entry.path().display(),
            about.permissions().mode(),
            about.len(),
            about.modified().unwrap()
        ));
        if about.is_dir() {
            found.extend(listing(&entry.path()));
        }
    }
    found
}

#[test]
fn a_whole_unit_is_collected_read_by_the_check_and_left_as_it_was() {
    let unit = Unit::new();
    let before = listing(&unit.root());
    let report = unit.collect();
    assert_eq!(listing(&unit.root()), before);
    for (key, value) in [
        ("machine", "armv7l"),
        ("cpu_features", "half vfp neon vfpv3 tls"),
        ("kernel", "3.12.25"),
        ("libc", "2.15"),
        ("software", "18.11.1"),
        ("root_mode", "ro"),
        ("usb", ""),
        ("i2c0", ""),
        ("tun", ""),
        ("wifi", ""),
        ("apple_rule", ""),
    ] {
        expect(&report, key, "ok", value);
    }
    expect(&report, "ncm", "absent", "");
    for key in ["free_system_kb", "free_data_kb"] {
        let (status, value) = &records(&report)[key];
        assert!(
            status == "ok" && value.parse::<u64>().is_ok(),
            "{key}: {report}"
        );
    }
    assert!(
        !report.contains("PRINT") && !report.contains("second"),
        "{report}"
    );
    let (code, shown) = judged(&report);
    assert_eq!(code, Some(0), "{shown}");
    assert!(shown.contains("result: no_obstacle_found"), "{shown}");
}

#[test]
fn what_is_missing_is_absent() {
    let unit = Unit::new();
    let root = unit.root();
    std::fs::remove_dir_all(&root).unwrap();
    for path in ["proc", "sys/class/net", "dev", "lib", "etc", "var"] {
        folder(&root, path);
    }
    put(&root, "dev/null", "");
    let report = unit.collect();
    for key in [
        "cpu_features",
        "kernel",
        "usb",
        "i2c0",
        "ncm",
        "tun",
        "libc",
        "software",
        "wifi",
        "apple_rule",
        "root_mode",
    ] {
        expect(&report, key, "absent", "");
    }
    let (code, shown) = judged(&report);
    assert_eq!(code, Some(0), "{shown}");
    assert!(shown.contains("result: not_possible"), "{shown}");
}

/// A folder that is not set up says nothing about what the unit has.
#[test]
fn an_empty_root_is_not_taken_for_a_unit_without_usb() {
    let unit = Unit::new();
    std::fs::remove_dir_all(unit.root()).unwrap();
    let report = unit.collect();
    for key in ["usb", "ncm", "wifi"] {
        expect(&report, key, "failed", "");
    }
}

/// A `/dev` that is not set up, as in a copy of a unit's files, says nothing about its devices.
#[test]
fn an_empty_dev_is_not_taken_for_a_unit_without_the_devices() {
    let unit = Unit::new();
    let dev = unit.root().join("dev");
    std::fs::remove_dir_all(&dev).unwrap();
    std::fs::create_dir_all(&dev).unwrap();
    let report = unit.collect();
    for key in ["i2c0", "tun"] {
        expect(&report, key, "failed", "");
    }
    put(&dev, "null", "");
    let report = unit.collect();
    for key in ["i2c0", "tun"] {
        expect(&report, key, "absent", "");
    }
}

/// A list of modules that is there and cannot be read may name the driver.
#[test]
fn a_list_of_modules_that_cannot_be_read_is_no_proof_that_the_driver_is_gone() {
    for list in ["modules.dep", "modules.builtin"] {
        let unit = Unit::new();
        let root = unit.root();
        let path = format!("lib/modules/3.12.25/{list}");
        folder(&root, &path);
        expect(&unit.collect(), "ncm", "failed", "");
        std::fs::remove_dir(root.join(&path)).unwrap();
        put(&root, &path, "");
        let rights = std::fs::Permissions::from_mode(0o000);
        std::fs::set_permissions(root.join(&path), rights).unwrap();
        // The most powerful user reads it all the same.
        if std::fs::read(root.join(&path)).is_err() {
            expect(&unit.collect(), "ncm", "failed", "");
        }
    }
}

#[test]
fn what_cannot_be_read_has_failed() {
    let unit = Unit::new();
    let root = unit.root();
    let shut = |path: &str, mode: u32| {
        let rights = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(root.join(path), rights).unwrap();
    };
    let paths = ["proc/cpuinfo", "etc/version", "dev", "sys/bus/usb", "lib"];
    for path in paths {
        shut(path, 0o000);
    }
    // The most powerful user reads it all the same.
    if std::fs::read(root.join("etc/version")).is_err() {
        let report = unit.collect();
        for key in [
            "cpu_features",
            "software",
            "i2c0",
            "tun",
            "usb",
            "ncm",
            "libc",
        ] {
            expect(&report, key, "failed", "");
        }
        let (code, shown) = judged(&report);
        assert_eq!(code, Some(3), "{shown}");
    }
    for path in paths {
        shut(path, 0o755);
    }
}

#[test]
fn it_finishes_without_any_tool_and_says_what_failed() {
    let unit = Unit::new();
    let nothing = tempfile::tempdir().unwrap();
    let report = unit.collect_with(nothing.path().to_str().unwrap());
    for key in ["machine", "free_system_kb", "free_data_kb"] {
        expect(&report, key, "failed", "");
    }
    expect(&report, "kernel", "ok", "3.12.25");
    expect(&report, "libc", "ok", "2.15");
    assert_eq!(judged(&report).0, Some(3));
    unit.tool("uname", "echo armv7l; exit 1");
    unit.tool("df", "echo nonsense");
    let report = unit.collect();
    for key in ["machine", "free_system_kb", "free_data_kb"] {
        expect(&report, key, "failed", "");
    }
}

#[test]
fn the_network_driver_is_found_however_the_kernel_carries_it() {
    for path in [
        "sys/module/cdc_ncm/x",
        "sys/bus/usb/drivers/cdc_ncm/x",
        "lib/modules/3.12.25/kernel/drivers/net/usb/cdc_ncm.ko",
    ] {
        let unit = Unit::new();
        put(&unit.root(), path, "");
        expect(&unit.collect(), "ncm", "ok", "");
    }
    for list in ["modules.dep", "modules.builtin"] {
        let unit = Unit::new();
        let line = "kernel/drivers/net/usb/usbnet.ko\nextra/cdc_ncm.ko: extra/a.ko\n";
        put(&unit.root(), &format!("lib/modules/3.12.25/{list}"), line);
        expect(&unit.collect(), "ncm", "ok", "");
    }
    let unit = Unit::new();
    put(
        &unit.root(),
        "lib/modules/3.12.25/modules.dep",
        "kernel/drivers/net/usb/usbnet.ko:\n",
    );
    expect(&unit.collect(), "ncm", "absent", "");
    // Which modules belong to this kernel is not known without its version.
    std::fs::remove_file(unit.root().join("proc/sys/kernel/osrelease")).unwrap();
    expect(&unit.collect(), "ncm", "failed", "");
}

#[test]
fn the_version_of_the_c_library_is_only_said_when_it_is_clear() {
    let unit = Unit::new();
    let lib = unit.root().join("lib");
    put(&lib, "arm-linux-gnueabihf/libc-2.15.so", "");
    expect(&unit.collect(), "libc", "ok", "2.15");
    put(&lib, "libc-2.19.so", "");
    expect(&unit.collect(), "libc", "failed", "");
    std::fs::remove_dir_all(&lib).unwrap();
    put(&lib, "libc.so.6", "");
    expect(&unit.collect(), "libc", "failed", "");
}

#[test]
fn every_value_is_made_safe() {
    let unit = Unit::new();
    let root = unit.root();
    put(
        &root,
        "etc/version",
        "a\tb\u{1b}[2J\rc d \u{e9} e\\n -n %s *\n",
    );
    let report = unit.collect();
    let (status, value) = &records(&report)["software"];
    assert_eq!(status, "ok");
    assert!(
        value.bytes().all(|b| (b' '..=b'~').contains(&b)),
        "{value:?}"
    );
    assert!(
        value.starts_with("a b [2J c d ") && value.ends_with("e\\n -n %s *"),
        "{value:?}"
    );
    assert_eq!(judged(&report).0, Some(0));
    // Too long to be a version, and a cut value could be taken for a whole one.
    put(&root, "etc/version", &"x".repeat(5000));
    expect(&unit.collect(), "software", "failed", "");
    put(&root, "etc/version", "\n");
    expect(&unit.collect(), "software", "failed", "");
}

#[test]
fn a_root_that_is_not_there_gives_no_report() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("collect.sh");
    std::fs::write(&file, script()).unwrap();
    let output = Command::new("/bin/sh")
        .arg(&file)
        .arg(dir.path().join("none"))
        .output()
        .unwrap();
    assert!(!output.status.success() && output.stdout.is_empty());
}

/// The text is printed for a person to run on a car: nothing in it writes a file, lists processes,
/// talks to the chip or opens a connection.
#[test]
fn the_text_only_reads() {
    let script = script();
    assert!(script.starts_with("#!/bin/sh\n"), "{script}");
    let code: Vec<&str> = script
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect();
    let code = code.join("\n");
    let quiet = code.replace("2>/dev/null", "").replace(">&2", "");
    assert!(!quiet.contains('>') && !quiet.contains("<<"), "{quiet}");
    let words: Vec<&str> = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-'))
        .collect();
    for forbidden in [
        "ps",
        "top",
        "rm",
        "mv",
        "cp",
        "tee",
        "touch",
        "mkdir",
        "mktemp",
        "chmod",
        "chown",
        "mount",
        "dd",
        "ln",
        "kill",
        "reboot",
        "insmod",
        "modprobe",
        "rmmod",
        "sysctl",
        "eval",
        "i2cget",
        "i2cset",
        "i2cdetect",
        "i2cdump",
        "ip",
        "ifconfig",
        "iw",
        "ssh",
        "scp",
        "nc",
        "wget",
        "curl",
        "telnet",
        "ping",
        "cat",
    ] {
        assert!(!words.contains(&forbidden), "{forbidden}");
    }
}
