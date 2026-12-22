// SPDX-License-Identifier: Apache-2.0
// Copyright (C) 2024-2026 SuperNovae Studio <contact@supernovae.studio>

//! The served registry (`GET /v1/workflows` · its metadata) under the
//! `--workflows` scope (#1369).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use super::registry::registry_scope;
use super::tests::{TestBackend, TestWorld, WORKFLOW, get_request, limits};
use super::{
    BoundServer, ExecutionDisposition, ResidentAuthority, ResidentConfig, ServerConfig, ServerError,
};

/// `--workflows` scopes the served registry (#1369): with the resident at
/// the project root and the listener on `workflows/`, the listing names only
/// what lives under `workflows/` (from the project root), and a workflow
/// outside it has no metadata route.
#[tokio::test(flavor = "multi_thread")]
async fn served_registry_is_scoped_to_the_workflows_directory() {
    let world = TestWorld::new();
    std::fs::write(
        world.root.path().join("top.nika"),
        WORKFLOW.replace("nika: root", "nika: top"),
    )
    .expect("a workflow outside the served registry");
    let backend = Arc::new(TestBackend::completes(ExecutionDisposition::Succeeded));
    let server = world
        .start_with_workflow_roots(backend, limits(), world.root.path(), &world.workflows)
        .await;

    let listed = server.request(&get_request("/v1/workflows")).await;
    assert_eq!(listed.status, 200, "{}", listed.body);
    let names = listed.json()["workflows"]
        .as_array()
        .expect("workflow list")
        .iter()
        .map(|value| value.as_str().expect("name").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["workflows/root.nika".to_owned()], "{names:?}");

    let inside = server
        .request(&get_request("/v1/workflows/workflows/root.nika"))
        .await;
    assert_eq!(inside.status, 200, "{}", inside.body);
    let outside = server.request(&get_request("/v1/workflows/top.nika")).await;
    assert_eq!(outside.status, 404, "{}", outside.body);
    server.stop().await.expect("stop");
}

#[test]
fn registry_names_stay_owned_relative_slash_canonical() {
    use super::registry::valid_workflow_name;
    assert!(valid_workflow_name("workflows/root.nika"));
    assert!(!valid_workflow_name(r"workflows\root.nika"));
    assert!(!valid_workflow_name("root.nika.yaml"));
    assert!(!valid_workflow_name("/abs/root.nika"));
    assert!(!valid_workflow_name("root.nika/"));
}

/// The three answers of the scope: the project itself, a folder inside it,
/// and a refusal for any other folder. « Not inside » is never read as
/// « the whole project ».
#[test]
fn a_served_folder_is_the_project_inside_it_or_refused() {
    let world = TestWorld::new();
    let root = world.root.path();
    let nested = world.workflows.join("team");
    std::fs::create_dir(&nested).expect("nested folder");
    let elsewhere = tempfile::tempdir().expect("another project");

    assert!(matches!(registry_scope(Some(root), root), Ok(None)));
    assert_eq!(
        registry_scope(Some(root), &world.workflows)
            .expect("inside")
            .as_deref(),
        Some("workflows")
    );
    assert_eq!(
        registry_scope(Some(root), &nested)
            .expect("nested")
            .as_deref(),
        Some("workflows/team")
    );
    for outside in [elsewhere.path(), root.parent().expect("above the project")] {
        assert!(
            matches!(
                registry_scope(Some(root), outside),
                Err(ServerError::WorkflowRootOutsideProject)
            ),
            "{}",
            outside.display()
        );
    }
    assert!(matches!(
        registry_scope(Some(root), &root.join("absent")),
        Err(ServerError::WorkflowRootUnnamed)
    ));
}

/// A folder whose name is not UTF-8 has no name a schedule or a job could
/// carry: it is refused, never served as the whole project.
#[cfg(target_os = "linux")]
#[test]
fn a_served_folder_with_no_utf8_name_is_refused() {
    use std::os::unix::ffi::OsStrExt as _;
    let world = TestWorld::new();
    let odd = world
        .root
        .path()
        .join(std::ffi::OsStr::from_bytes(b"odd-\xff"));
    std::fs::create_dir(&odd).expect("a folder whose name is not UTF-8");
    assert!(matches!(
        registry_scope(Some(world.root.path()), &odd),
        Err(ServerError::WorkflowRootUnnamed)
    ));
}

/// A listener asked to serve a folder outside the resident's project is
/// refused before its address is bound.
#[tokio::test(flavor = "multi_thread")]
async fn a_served_folder_outside_the_project_is_refused_before_binding() {
    let world = TestWorld::new();
    let elsewhere = tempfile::tempdir().expect("another project");
    // The port stays occupied: a listener reached first would refuse otherwise.
    let canary = std::net::TcpListener::bind("127.0.0.1:0").expect("port canary");
    let address = canary.local_addr().expect("local address");
    let resident = ResidentConfig::new(&world.state)
        .with_limits(limits())
        .with_workflow_root(world.root.path());
    let backend = Arc::new(TestBackend::completes(ExecutionDisposition::Succeeded));
    let authority = ResidentAuthority::open(resident, backend)
        .await
        .expect("authority");
    let refusal = BoundServer::attach(
        ServerConfig::new(address, elsewhere.path(), &world.token),
        &authority,
    )
    .await
    .err()
    .expect("the launch is refused");
    assert!(
        matches!(refusal, ServerError::WorkflowRootOutsideProject),
        "{refusal}"
    );
    authority.serve_until(async {}).await.expect("stop");
}
