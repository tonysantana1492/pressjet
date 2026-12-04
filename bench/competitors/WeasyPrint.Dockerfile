FROM python:3.15-slim@sha256:08a4c22c92b79ec821a7ad49768480039ee5b7accac3955228e75366e30abc8e
RUN apt-get update && apt-get install -y --no-install-recommends libpango-1.0-0 libpangoft2-1.0-0 fonts-liberation && rm -rf /var/lib/apt/lists/*
COPY requirements.txt /opt/bench/requirements.txt
RUN pip install --no-cache-dir -r /opt/bench/requirements.txt
ENV XDG_CACHE_HOME=/tmp/bench-cache
COPY weasyprint_server.py /opt/bench/server.py
USER nobody
ENTRYPOINT ["python", "/opt/bench/server.py"]
