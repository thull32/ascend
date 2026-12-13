# A small image holding both programs: static binaries, run as a non-root user.
#   docker build -t jobq-go .
#   docker run --rm -p 8080:8080 -e DATABASE_URL=... jobq-go
#   docker run --rm -e JOBQ_URL=... -e JOBQ_QUEUE=... --entrypoint /usr/local/bin/jobq-worker jobq-go
#
# Both bases are pinned by digest, so a rebuild uses the same bytes; bump a
# digest on purpose (docker buildx imagetools inspect <image:tag>).
FROM golang:1.27.1-trixie@sha256:8f58fd67ea075142d947a60e0caa4317746a55118d312f027793d382c7741734 AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY . .
# Without cgo the binaries need no libc, so the final image needs no distribution.
RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/ ./cmd/...

FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5
COPY --from=build /out/ /usr/local/bin/
ENV JOBQ_ADDR=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/jobq"]
