# hosted-ops: the hosted service layer's own program (build spec A6, A7): which modules a
# customer has chosen, metering per module, and the budget. A client of the hub's API, signed
# in as the operator's account; it holds no database or object-store address or credential.
FROM kodehub/hosted-bins:dev AS bins

FROM debian:trixie-slim
RUN useradd -m -u 10001 kodehub
COPY --from=bins /hosted-ops /usr/local/bin/
USER kodehub
CMD ["hosted-ops", "serve"]
