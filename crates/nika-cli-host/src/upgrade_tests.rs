// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

use super::*;
use serde_json::json;

#[test]
fn accepts_only_stable_published_tags() {
    let mut release = json!({"tag_name": "v0.127.0", "draft": false, "prerelease": false});
    assert_eq!(published_tag(&release).unwrap(), "0.127.0");
    for tag in ["v0.127", "v0.127.0/asset", "v0.127.0-rc.1", "nightly"] {
        release["tag_name"] = json!(tag);
        assert!(published_tag(&release).is_err());
    }
    release["tag_name"] = json!("v0.127.0");
    for key in ["draft", "prerelease"] {
        release[key] = json!(true);
        assert!(published_tag(&release).is_err());
        release[key] = json!(false);
    }
}

#[test]
fn requires_one_exact_asset_checksum() {
    let hash = "ab".repeat(32);
    let entry = format!("{hash}  my-archive\n");
    assert_eq!(checksum(&entry, "my-archive").unwrap(), hash);
    for broken in [
        entry.repeat(2),
        entry.replace("my-archive", "other-my-archive"),
        entry.replace(&hash, "notahex"),
        entry.replace(&hash, &"zz".repeat(32)),
    ] {
        assert!(checksum(&broken, "my-archive").is_err());
    }
}

#[test]
fn dispatch_follows_the_installation_and_the_selected_channel() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let local = home.join(".local/bin");
    fs::create_dir_all(&local).unwrap();
    let launcher = local.join("nika");
    let payload = home.join(".nika/releases/official-v0.126.1/nika");
    assert!(matches!(
        owner(&launcher, &launcher, home, None, None),
        Owner::Standalone
    ));
    fs::write(
        &launcher,
        "#!/bin/bash\n# nika channel proxy written by nikaup (fixture)\n",
    )
    .unwrap();
    assert!(
        matches!(owner(&payload, &launcher, home, None, None), Owner::Nikaup { manager, .. } if manager == local.join("nikaup"))
    );
    assert!(matches!(
        owner(&payload, &launcher, home, None, Some("dev")),
        Owner::Other(_)
    ));
    assert!(matches!(
        owner(&payload, &payload, home, None, None),
        Owner::Other(_)
    ));
    let project = home.join("project/bin/nika");
    assert!(matches!(
        owner(&project, &project, home, None, None),
        Owner::Other(_)
    ));
    let keg = home.join("opt/Cellar/nika/0.125.2");
    let exe = keg.join("bin/nika");
    assert!(
        matches!(owner(&exe, &exe, home, None, None), Owner::Brew { keg: found, brew } if found == keg && brew == home.join("opt/bin/brew"))
    );
}

#[test]
fn publishes_verified_executable_and_preserves_a_replaced_or_invalid_target() {
    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("installed-nika");
    let payload = temp.path().join("nika");
    fs::write(&dest, "previous").unwrap();
    fs::write(&payload, "#!/bin/sh\necho 'nika 1.2.3 (test)'\n").unwrap();
    let archive = temp.path().join("release.tar.gz");
    call(
        Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(temp.path())
            .arg("nika"),
    )
    .unwrap();
    let digest = format!("{:x}", Sha256::digest(fs::read(&archive).unwrap()));
    let original = fs::File::open(&dest).unwrap();
    assert!(install_archive(&dest, &archive, "invalid", "1.2.3", &original).is_err());
    assert!(install_archive(&dest, &archive, &digest, "1.2.4", &original).is_err());
    assert_eq!(fs::read_to_string(&dest).unwrap(), "previous");
    install_archive(&dest, &archive, &digest, "1.2.3", &original).unwrap();
    verify_version(&dest, "1.2.3").unwrap();
    assert!(install_archive(&dest, &archive, &digest, "1.2.3", &original).is_err());
}
