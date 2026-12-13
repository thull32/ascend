# jobq in Rust. `make help` lists the targets.
#
# The database is the one in ../../docker-compose.yml (`make db`); point
# DATABASE_URL elsewhere to use another. Targets that run the programs build
# them first, in release mode.

DATABASE_URL ?= postgres://jobq:jobq@127.0.0.1:5440/jobq
JOBQ_ADDR ?= 127.0.0.1:8080
QUEUE ?= default
M ?= m2
CONFORMANCE := ../../conformance
BIN := $(abspath target/release)

.PHONY: help build test lint fmt check run worker db conformance image clean

help: ## list the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  %-12s %s\n", $$1, $$2}'

build: ## build both programs (release)
	cargo build --release --locked

test: ## unit and integration tests; the Postgres store's too if DATABASE_URL is exported
	cargo test --locked

lint: ## formatting and clippy, warnings as errors
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings

fmt: ## format the code
	cargo fmt

check: lint test ## what CI runs on this project

run: build ## run the server on JOBQ_ADDR against DATABASE_URL
	DATABASE_URL='$(DATABASE_URL)' JOBQ_ADDR='$(JOBQ_ADDR)' JOBQ_BACKOFF_SCALE_MS=20 $(BIN)/jobq

worker: build ## run a worker on QUEUE against the server on JOBQ_ADDR
	JOBQ_URL='http://$(JOBQ_ADDR)' JOBQ_QUEUE='$(QUEUE)' $(BIN)/jobq-worker

db: ## start Postgres from ../../docker-compose.yml
	docker compose -f ../../docker-compose.yml up -d --wait

conformance: build ## run conformance milestone M (m2..m5) against the server `make run` started
	cd $(CONFORMANCE) && JOBQ_URL='http://$(JOBQ_ADDR)' JOBQ_BACKOFF_SCALE_MS=20 \
		DATABASE_URL='$(DATABASE_URL)' JOBQ_SERVER_CMD='$(BIN)/jobq' JOBQ_WORKER_CMD='$(BIN)/jobq-worker' \
		python3 -m unittest discover -v -p '$(M)_*.py'

image: ## build the container image, tagged jobq-rust
	docker build -t jobq-rust .

clean: ## remove build output
	cargo clean
