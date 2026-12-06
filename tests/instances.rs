//! Instance isolation in dev mode without systemd or privileged paths.

mod support;

use gllmh::frame::Peer;
use gllmh::protocol::broker::{self, HelloInput, HelloOutput};
use tokio::net::UnixStream;
use tokio::process::Command;

#[tokio::test]
async fn named_runtimes_share_an_xdg_root_with_separate_sockets() {
    let dir = tempfile::tempdir().unwrap();
    let mut children = Vec::new();
    for instance in ["one", "two"] {
        let db = dir.path().join(format!("{instance}.db"));
        let mut broker = Command::new(support::gllmh_bin());
        broker
            .args(["serve", "--dev", "--profile", "pair", "--config-dir"])
            .arg(support::fixture("pair"))
            .arg("--db")
            .arg(&db)
            .env("GLLMH_INSTANCE", instance)
            .env_remove("GLLMH_RUN_DIR")
            .env("XDG_RUNTIME_DIR", dir.path())
            .kill_on_drop(true);
        children.push(broker.spawn().unwrap());
        let socket = dir.path().join(format!("gllmh/{instance}/users/alice.sock"));
        support::dev::wait_connectable(&socket).await;
        let (peer, _incoming) = Peer::spawn_unix(UnixStream::connect(&socket).await.unwrap());
        let hello: HelloOutput =
            peer.request(broker::HELLO, &HelloInput { protocol: gllmh::protocol::PROTOCOL_VERSION }).await.unwrap();
        assert_eq!(hello.user, "alice");
        drop(peer);
        assert!(db.exists());

        let data_root = dir.path().join(instance);
        children.push(
            Command::new(support::gllmh_bin())
                .args(["valet", "--dev", "--instance", instance, "--user", "bob", "--data-root"])
                .arg(&data_root)
                .env_remove("GLLMH_RUN_DIR")
                .env("XDG_RUNTIME_DIR", dir.path())
                .kill_on_drop(true)
                .spawn()
                .unwrap(),
        );
        support::dev::wait_connectable(&data_root.join("bob/local.sock")).await;
    }
    for mut child in children {
        child.kill().await.unwrap();
    }
}
