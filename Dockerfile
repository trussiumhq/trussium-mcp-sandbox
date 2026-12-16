FROM python:3.12-slim

WORKDIR /app

COPY pyproject.toml README.md ./
COPY src ./src

ENV PLAYWRIGHT_BROWSERS_PATH=/ms-playwright \
    WORKSPACE_ROOT=/workspace \
    HOST=0.0.0.0 \
    PORT=8080

RUN apt-get update && apt-get install -y --no-install-recommends libatomic1 \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --no-cache-dir ".[browser]" \
    && playwright install --with-deps chromium \
    && chmod -R a+rX /ms-playwright

RUN useradd --create-home --uid 10001 sandbox \
    && mkdir -p /workspace /var/lib/trussium-mcp-sandbox \
    && chown -R sandbox:sandbox /workspace /app /var/lib/trussium-mcp-sandbox

USER sandbox

EXPOSE 8080

CMD ["trussium-mcp-sandbox"]
