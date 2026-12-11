# Python test type: the worker base's interpreter; bundles vendor pytest and dependencies.
FROM kodehub/core-worker:dev
LABEL kodehub.test-container-type="python" kodehub.layers="core,python"
