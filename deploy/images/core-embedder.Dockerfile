# core-embedder (D-184): Kodehub's own small embedding model, so templates are found by idea
# without any outside service. nomic-embed-text v1.5 (768 dimensions), 6-bit quantized:
# 113 MB, the best search quality near the 100 MB the owner set. Served by llama.cpp's server,
# which answers the OpenAI-style POST /v1/embeddings. Both pinned: the server image by digest
# (llama.cpp build 13449, commit 0e66caddc), the model by its repository commit and sha256.
FROM ghcr.io/ggml-org/llama.cpp@sha256:b5197d09c3a2c93bd2b8348b4e9c1080975213ed101f3af1b96276f27ab9a30b
ADD --checksum=sha256:9b335d0801aded377a055257f7cf046daa48dd0bc2a7c2ea3300168c154b1fd9 \
    https://huggingface.co/nomic-ai/nomic-embed-text-v1.5-GGUF/resolve/0188c9bf409793f810680a5a431e7b899c46104c/nomic-embed-text-v1.5.Q6_K.gguf \
    /models/nomic-embed-text-v1.5.Q6_K.gguf
RUN chmod 0444 /models/nomic-embed-text-v1.5.Q6_K.gguf
USER 10001
EXPOSE 8080
ENTRYPOINT ["/app/llama-server"]
CMD ["--model", "/models/nomic-embed-text-v1.5.Q6_K.gguf", "--alias", "nomic-embed-text-v1.5", \
     "--embeddings", "--pooling", "mean", "--ctx-size", "2048", "--batch-size", "2048", \
     "--ubatch-size", "2048", "--parallel", "2", "--threads", "2", "--host", "0.0.0.0", "--port", "8080"]
