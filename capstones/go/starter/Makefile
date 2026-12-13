# jobq in Go. `make help` lists the targets.
#
# The database is the one in docker-compose.yml (`make db`); point
# DATABASE_URL elsewhere to use another. Targets that run the programs build
# them first.

DATABASE_URL ?= postgres://jobq:jobq@127.0.0.1:5440/jobq
JOBQ_ADDR ?= 127.0.0.1:8080
QUEUE ?= default
M ?= m2
# The suite and the compose file: beside this Makefile when the project was
# copied out with them, else two directories up, where they sit in Ascend's
# repository. Either can be set on the command line.
CONFORMANCE ?= $(if $(wildcard conformance/harness.py),conformance,../../conformance)
COMPOSE_FILE ?= $(if $(wildcard docker-compose.yml),docker-compose.yml,../../docker-compose.yml)
BIN := $(abspath bin)

.PHONY: help build test lint fmt check run worker db conformance image clean

help: ## list the targets
	@grep -E '^[a-z-]+:.*## ' $(MAKEFILE_LIST) | awk -F':.*## ' '{printf "  %-12s %s\n", $$1, $$2}'

build: ## build both programs into bin/
	go build -o bin/ ./cmd/...

test: ## unit tests with the race detector; the Postgres store's too if JOBQ_TEST_DATABASE_URL is exported
	go test -race ./...

lint: ## gofmt, go vet and staticcheck
	@test -z "$$(gofmt -l .)" || { echo "not gofmt'ed:"; gofmt -l .; exit 1; }
	go vet ./...
	go tool staticcheck ./...

fmt: ## format the code
	gofmt -w .

check: lint test ## what CI runs on this project

run: build ## run the server on JOBQ_ADDR against DATABASE_URL
	DATABASE_URL='$(DATABASE_URL)' JOBQ_ADDR='$(JOBQ_ADDR)' JOBQ_BACKOFF_SCALE_MS=20 $(BIN)/jobq

worker: build ## run a worker on QUEUE against the server on JOBQ_ADDR
	JOBQ_URL='http://$(JOBQ_ADDR)' JOBQ_QUEUE='$(QUEUE)' $(BIN)/jobq-worker

db: ## start Postgres from docker-compose.yml
	docker compose -f $(COMPOSE_FILE) up -d --wait

conformance: build ## run conformance milestone M (m2..m5) against the server `make run` started
	cd $(CONFORMANCE) && JOBQ_URL='http://$(JOBQ_ADDR)' JOBQ_BACKOFF_SCALE_MS=20 \
		DATABASE_URL='$(DATABASE_URL)' JOBQ_SERVER_CMD='$(BIN)/jobq' JOBQ_WORKER_CMD='$(BIN)/jobq-worker' \
		python3 -m unittest discover -v -p '$(M)_*.py'

image: ## build the container image, tagged jobq-go
	docker build -t jobq-go .

clean: ## remove build output
	rm -rf bin
