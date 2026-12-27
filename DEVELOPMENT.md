## Development

**Requirements:**

- Current version of stable Rust
- [`just`](https://github.com/casey/just) task runner
- [`nextest`](https://nexte.st) test runner
- [`pre-commit`](https://pre-commit.com/)
- yq (YAML processor)

### Tasks

**Testing**

- `just test` Run all tests that need no network, except the code examples in the
  documentation: `cargo test --doc --features rss,userdata` compiles those
- `just unittest` Run unit tests
- `just testyt` Run YouTube integration tests (they talk to YouTube and are ignored by
  default; ask the owner before running them)
- `just testyt-cookie` Same, with the tests that need the login of a test account
- `just testintl` Run YouTube integration tests for all supported languages (this takes
  a long time)
- `YT_LANG=de just testyt` Run YouTube integration tests for a specific language

**Tools**

- `just testfiles` Download missing testfiles for unit tests
  - The files with user data come from the logged-in account and need
    `cargo run -p rustypipe-codegen download-testfiles --user-data`. Remove all personal
    data from them before committing them.
- `just report2yaml` Convert RustyPipe reports into a more readable yaml format
  (requires `yq`)
