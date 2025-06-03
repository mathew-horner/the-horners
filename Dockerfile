FROM rust:latest

WORKDIR /usr/src/the-horners
COPY . .
RUN cargo install --path .
CMD ["the-horners"]
