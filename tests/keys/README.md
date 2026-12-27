# Keys for tests only

`test-only-a.der` and `test-only-b.der` are RSA private keys made for `tests/access.rs`, which signs its own tokens with them and serves their public halves from a mock server. They have never been used anywhere else, and give access to nothing.
