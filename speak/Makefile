BUILD := build
BIN   := $(HOME)/.local/bin

.PHONY: all build install models clean

all: build

build:
	go build -o $(BUILD)/gruve-voices ./local
	cargo build --release --manifest-path phonon/Cargo.toml --locked --target-dir phonon/target
	install -Dm755 phonon/target/release/gruve-phonon $(BUILD)/gruve-phonon

install: build
	install -Dm755 $(BUILD)/gruve-voices $(BIN)/gruve-voices
	install -Dm755 $(BUILD)/gruve-phonon $(BIN)/gruve-phonon

models:
	scripts/fetch-models all

clean:
	rm -rf $(BUILD)
	cargo clean --manifest-path phonon/Cargo.toml --target-dir phonon/target
