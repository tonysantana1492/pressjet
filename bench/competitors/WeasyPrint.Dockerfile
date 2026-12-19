FROM python:3.15-slim@sha256:b70a7fb3e60ceaf202ec9643be7d05cfddd334840ec58c54cda64242d743e41d
RUN apt-get update && apt-get install -y --no-install-recommends libpango-1.0-0 libpangoft2-1.0-0 fonts-liberation && rm -rf /var/lib/apt/lists/*
COPY requirements.txt /opt/bench/requirements.txt
RUN pip install --no-cache-dir -r /opt/bench/requirements.txt
ENV XDG_CACHE_HOME=/tmp/bench-cache
COPY weasyprint_server.py /opt/bench/server.py
USER nobody
ENTRYPOINT ["python", "/opt/bench/server.py"]
