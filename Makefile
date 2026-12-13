# Convenience targets for lrfl.

BIN := lrfl

.PHONY: build test lint fmt fmt-check check smoke verify dev install

build: SIGN_TARGET = target/release/$(BIN)
build:
	cargo build --release
	@$(SIGN)

test:
	cargo test --all --features test-keys

lint:
	cargo clippy --all-targets --features test-keys -- -D warnings
	cargo clippy -- -D warnings

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

check: fmt-check lint test

# The release build has no tests' key store and no test portal (the feature
# `test-keys`), so a variable cannot move its keychain or its hosts.
smoke: SIGN_TARGET = target/release/$(BIN)
smoke:
	cargo build --release
	@$(SIGN)
	@for v in LRFL_TEST_KEYS LRFL_TEST_PORTAL; do \
		! grep -aq $$v target/release/$(BIN) || { echo "smoke: a release build holds $$v"; exit 1; }; done
	./target/release/$(BIN) --version
	./target/release/$(BIN) --help >/dev/null
	./target/release/$(BIN) mcp --list-tools >/dev/null
	@echo "smoke ok"

verify: fmt-check lint test smoke
	@echo "verify ok"

# Debug build re-signed with the stable pk-cli-codesign identity so macOS
# keychain "Always Allow" grants survive rebuilds (see cli-common/scripts).
dev: SIGN_TARGET = target/debug/$(BIN)
dev:
	cargo build
	@$(SIGN)

# `cargo install` ad-hoc signs, giving the binary a new code identity every
# time. macOS scopes keychain "Always Allow" grants to that identity, so an
# unsigned reinstall silently revokes them. Re-signing with the stable shared
# identity keeps one grant valid across every future install.
#
# `--locked` builds from Cargo.lock. Without it `cargo install` ignores the
# lockfile and resolves the newest semver-compatible crates, which are not the
# versions the tests and `cargo audit` ran against.
install: SIGN_TARGET = $${CARGO_INSTALL_ROOT:-$$HOME/.cargo}/bin/$(BIN)
install:
	cargo install --path . --locked --force
	@$(SIGN)

# Shared re-signing step. No-ops with a note when the helper or identity is
# absent (CI, Linux, a machine that hasn't run setup-dev-signing.sh).
define SIGN
if [ -x "$$HOME/Dev/cli-common/scripts/dev-sign.sh" ]; then \
	"$$HOME/Dev/cli-common/scripts/dev-sign.sh" "$(SIGN_TARGET)"; \
else echo "cli-common/scripts/dev-sign.sh not found — $(SIGN_TARGET) left ad-hoc signed"; fi
endef
