# A small image holding both programs: static binaries, run as a non-root user.
#   docker build -t jobq-go .
#   docker run --rm -p 8080:8080 -e DATABASE_URL=... jobq-go
#   docker run --rm -e JOBQ_URL=... -e JOBQ_QUEUE=... --entrypoint /usr/local/bin/jobq-worker jobq-go
FROM golang:1.27 AS build
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY . .
# Without cgo the binaries need no libc, so the final image needs no distribution.
RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /out/ ./cmd/...

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /out/ /usr/local/bin/
ENV JOBQ_ADDR=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/jobq"]
