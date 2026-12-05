# Repository policy

- `huzaifah1530-bot/AirpodSwitcher` holds both the source and the releases.
- Do not create, update or delete GitHub Releases or tags unless the user explicitly asks. A push or a version bump is not permission to publish.
- CI builds upload workflow artifacts only. `release.yml` is manual (`workflow_dispatch`) and is the only thing that publishes.

# Working on this repo

- `desktop/` is the Windows listener (Rust). On Windows: `cargo clippy --all-targets -- -D warnings`, `cargo test`.
- `ios/Hop/` is the SwiftUI app. It can only be compiled on macOS, so the `iOS Build` workflow is the compiler. Read its log after every Swift change.
- The link protocol is defined in `docs/protocol.md` and implemented twice: `desktop/src/link/` and `ios/Hop/Hop/Link/`. Change both together. If crypto changes, regenerate vectors with `cargo run --example kat > interop/kat.json` (from `desktop/`, using cmd redirection so the file stays UTF-8) and keep `link-interop.yml` green.
