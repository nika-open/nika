// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The fix a project file that does not read is refused with.

use std::path::Path;

use super::{FILE_NAME, ProjectError, ProjectErrorKind, discover};

const NO_PERMISSION: &str =
    "fix the permissions, or remove the file — an absent file is pure defaults";
const NOT_A_FILE: &str = "put a text file there (UTF-8, at most 1 MiB), or remove what is there — \
                          an absent file is pure defaults";

/// The fix `discover` gives once `write` made what stands under the project file's name.
fn fix_of(what: &str, write: &dyn Fn(&Path)) -> String {
    let dir = std::env::temp_dir().join(format!("nika-project-fix-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dir");
    write(&dir.join(FILE_NAME));
    let refused = discover(&dir).expect_err(what);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        refused.kind(),
        ProjectErrorKind::Unreadable,
        "{what}: {refused}"
    );
    refused.remedy().to_owned()
}

/// No permission repairs a folder, a file that is not text or one that is too big: only a
/// refused access is said to be one.
#[test]
fn only_a_refused_access_is_fixed_by_its_permissions() {
    let folder = |at: &Path| std::fs::create_dir(at).expect("a folder of that name");
    let not_text = |at: &Path| std::fs::write(at, [b'n', 0xff, 0xfe]).expect("bytes");
    let too_big = |at: &Path| {
        let bytes = usize::try_from(super::PROJECT_FILE_BOUND).expect("bound") + 1;
        std::fs::write(at, vec![b'#'; bytes]).expect("a big file");
    };
    assert_eq!(fix_of("folder", &folder), NOT_A_FILE);
    assert_eq!(fix_of("not-text", &not_text), NOT_A_FILE);
    assert_eq!(fix_of("too-big", &too_big), NOT_A_FILE);
    #[cfg(unix)]
    {
        let looping = |at: &Path| std::os::unix::fs::symlink(at, at).expect("a link to itself");
        assert_eq!(fix_of("loop", &looping), NOT_A_FILE);
    }
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    let refused = ProjectError::io(Path::new(FILE_NAME), &denied);
    assert_eq!(refused.remedy(), NO_PERMISSION);
}
