FROM golang:1.26-alpine AS build
WORKDIR /src
COPY server/go.mod server/go.sum ./
RUN go mod download
COPY server/ .
RUN CGO_ENABLED=0 go build -ldflags="-s -w" -o /kick-server .

FROM gcr.io/distroless/static-debian12:nonroot
COPY --from=build /kick-server /kick-server
EXPOSE 8080
ENTRYPOINT ["/kick-server"]
