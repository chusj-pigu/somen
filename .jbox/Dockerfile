ARG JBOX_BASE_IMAGE
FROM ${JBOX_BASE_IMAGE}

# This image extends jbox's Debian-based jcode runtime.
# Rust, Python/uv, Node/pnpm, TypeScript, Vite, ESLint, Playwright, CUDA compiler/runtime development tools (GPU access not provided), native build tools, ripgrep, jq, sqlite3, rsync, ShellCheck, rclone, Quarto and ArtCraft CLIs are already installed.
# Add project-specific tools with a command such as:
# RUN apt-get update && apt-get install -y --no-install-recommends tree wget && rm -rf /var/lib/apt/lists/*
