# Any machine with Docker (Linux, macOS, Windows). Build from the folder that holds agent.toml:
#   docker build -f <eDots>/deploy/docker/Dockerfile -t edots .
# (the folder holds agent.toml; when it is not an eDots checkout itself, eDots comes from GitHub)
#   docker run -d --name edots --restart unless-stopped --env-file .env -v "$PWD/output:/app/output" edots
# Secrets come in only through --env-file: keep .env, output/ and other private files out of the
# image with a .dockerignore next to agent.toml (e.g. lines: .env  output  .git).
FROM python:3.12-slim
ENV PYTHONUNBUFFERED=1
WORKDIR /app
COPY . /app
RUN if [ -f /app/pyproject.toml ] && grep -q 'name = "edots"' /app/pyproject.toml; \
    then pip install --no-cache-dir "/app[full]"; \
    else pip install --no-cache-dir "edots[full] @ git+https://github.com/bindalbhikan/Ultron.git"; fi
CMD ["edots-py", "serve"]
