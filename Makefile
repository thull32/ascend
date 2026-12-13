# Common tasks. `make help` lists them.
SHELL := bash
.DEFAULT_GOAL := help
PG_CONTAINER ?= ascend-pg

help: ## Show this help
	@grep -E '^[a-zA-Z0-9_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-16s\033[0m %s\n", $$1, $$2}'

db: ## Start local Postgres 17 on :5433 (docker)
	@docker start $(PG_CONTAINER) 2>/dev/null || docker run -d --name $(PG_CONTAINER) -e POSTGRES_USER=ascend -e POSTGRES_PASSWORD=ascend -e POSTGRES_DB=ascend -p 5433:5432 postgres:17-alpine

web: ## Build the SPA into web/dist (embedded by the server at compile time)
	cd web && pnpm install --frozen-lockfile && pnpm build

grader: ## Fetch the grader's WebAssembly runtimes (CPython, QuickJS) into runtimes/grader
	bash scripts/grader-runtimes.sh runtimes/grader
	cargo run -q -p ascend-api -- --prepare-grader runtimes/grader

builder: ## Prepare the builder's toolchain workspace in runtimes/builder, with the Rust and Go pinned in crates/builder/toolchain
	bash scripts/builder-toolchains.sh runtimes/builder

build: web ## Build the server (debug)
	cargo build -p ascend-api

run: db build ## Build everything and run the server on :8080 (run `make grader` once first)
	CONTENT_DIR=./content cargo run -p ascend-api

dev: db ## Run API (:8080) and Vite dev server (:5173) with hot reload
	@echo "API: cargo run -p ascend-api   |   Web: cd web && pnpm dev"
	@(CONTENT_DIR=./content cargo run -p ascend-api &) ; cd web && pnpm dev

check: ## Everything CI runs, locally (Rust and Go tests skip without `make grader builder`)
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cargo clippy -p ascend-builder --all-targets --features server -- -D warnings
	cargo test --workspace
	cargo test -p ascend-builder --features server --lib --bins --test service
	cargo run -q -p ascend-core --example validate_content -- ./content
	python3 scripts/validate_problems.py
	python3 scripts/check_program_exercises.py
	python3 scripts/check_code_blocks.py
	python3 -m unittest discover -s scripts/tests
	cd web && pnpm typecheck && pnpm test

content: ## Validate curriculum and practice problems
	cargo run -q -p ascend-core --example validate_content -- ./content
	python3 scripts/validate_problems.py
	python3 scripts/shuffle_quiz_options.py --check
	python3 scripts/check_program_exercises.py
	python3 scripts/check_code_blocks.py

solutions: ## Grade every reference solution with the server's grader (needs `make grader`)
	cargo run -q -p ascend-api -- --grade-solutions

quizzes: ## Put quiz options in canonical shuffled order and print answer-bias stats
	python3 scripts/shuffle_quiz_options.py
	python3 scripts/quiz_stats.py

minutes: ## Recompute every lesson's reading time from its prose and exercises
	python3 scripts/recompute_minutes.py

e2e: ## Run Playwright against a running server on :8080 (uses the Playwright docker image)
	docker run --rm --user $$(id -u):$$(id -g) --network host -v $(PWD)/web:/work -w /work -e HOME=/tmp -e BASE_URL=http://localhost:8080 \
	  mcr.microsoft.com/playwright:v1.65.0-noble npx playwright test

# capstones/ci.sh, which CI runs, against `make db`'s server in databases of the capstones' own:
# DATABASE_URL=postgres://ascend:ascend@localhost:5433/$(CAPSTONES_DB), and the $(CAPSTONES_DB)_go and
# $(CAPSTONES_DB)_rust that ci.sh derives from it. Created here when missing (ci.sh creates them itself only
# with psql on PATH). Needs Go 1.27+, Rust 1.98.1+ and Python 3.11+ (capstones/README.md).
CAPSTONES_DB ?= capstones
capstones: db ## Check the capstones' references and starters (capstones/ci.sh, a few minutes)
	@for _ in $$(seq 30); do docker exec $(PG_CONTAINER) pg_isready -qU ascend && break; sleep 1; done
	@for d in $(CAPSTONES_DB) $(CAPSTONES_DB)_go $(CAPSTONES_DB)_rust; do \
	  docker exec $(PG_CONTAINER) psql -U ascend -d postgres -tAc "SELECT 1 FROM pg_database WHERE datname = '$$d'" | grep -q 1 || \
	  docker exec $(PG_CONTAINER) createdb -U ascend "$$d"; done
	DATABASE_URL=postgres://ascend:ascend@localhost:5433/$(CAPSTONES_DB) capstones/ci.sh

image: ## Build the production image
	docker build -t ascend:local .

image-builder: ## Build the build service's image (compiles learners' Rust and Go)
	docker build -f ops/builder/Dockerfile -t ascend-builder:local .

.PHONY: help db web grader builder solutions build run dev check content quizzes minutes e2e capstones image image-builder
