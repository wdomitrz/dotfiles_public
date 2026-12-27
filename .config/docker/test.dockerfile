FROM my_base:local

# Copy recent configs
COPY --chown=user:user "./.git" "./.git"
RUN git checkout -- .

# Sanitize, then fail if anything changed
RUN ./.local/bin/sanitize_synced_files.sh \
  && git diff --exit-code \
  && git diff --cached --exit-code \
  && test -z "$(git status --porcelain)"
