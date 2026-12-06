# hd60-linux: common tasks. `make help` lists them.

CARGO ?= cargo

.PHONY: help build test test-hardware lint fmt check deb install uninstall firmware doctor clean

help: ## Show this help
	@grep -hE '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  %-14s %s\n", $$1, $$2}'

build: ## Build release binaries (target/release/hd60, hd60d)
	$(CARGO) build --release --locked

test: ## Run the test suite (no hardware needed)
	$(CARGO) test --locked

test-hardware: ## Run hardware tests (card, v4l2loopback, PipeWire; pauses the service)
	-systemctl --user stop hd60d.service
	HD60_FIRMWARE=$${HD60_FIRMWARE:-$(HOME)/.local/share/hd60/hd60-bridge.bin} \
		$(CARGO) test --release --locked -- --ignored --test-threads=1; \
		status=$$?; systemctl --user start hd60d.service; exit $$status

lint: ## Formatting and clippy checks, as CI runs them
	$(CARGO) fmt --check
	$(CARGO) clippy --locked --all-targets -- -D warnings

fmt: ## Format the code
	$(CARGO) fmt

check: lint test ## Everything CI checks

deb: ## Build the Debian package (needs `cargo install cargo-deb`)
	$(CARGO) deb --locked

install: ## Build and install for this user (the udev rule and module config need sudo)
	./install.sh

uninstall: ## Remove what `make install` installed (the firmware is kept)
	./install.sh --uninstall

firmware: build ## Download Elgato's software and install the card's firmware
	scripts/fetch-firmware.sh target/release/hd60

doctor: build ## Check the setup
	target/release/hd60 doctor

clean: ## Remove build output
	$(CARGO) clean
