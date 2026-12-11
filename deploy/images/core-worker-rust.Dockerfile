# Rust test type: nothing beyond the worker base (bundles carry their test binary).
FROM kodehub/core-worker:dev
LABEL kodehub.test-container-type="rust" kodehub.layers="core,rust"
