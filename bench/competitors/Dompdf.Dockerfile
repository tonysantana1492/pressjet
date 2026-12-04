FROM composer:2@sha256:5b2137f112f939a92788ceb5e55f54859d9dbf467a44037cf7760bdda949f365 AS dependencies
WORKDIR /opt/bench
COPY dompdf/composer.json dompdf/composer.lock ./
RUN composer install --no-dev --no-interaction --no-progress --classmap-authoritative

FROM php:8.6-cli@sha256:9bc69093cdff73d2dcf12bc34f4c308b8496a27dc3e6a4d0c332877289c6bf13
COPY --from=dependencies /opt/bench/vendor /opt/bench/vendor
COPY dompdf_server.php /opt/bench/index.php
USER nobody
ENTRYPOINT ["php", "-d", "memory_limit=900M", "-S", "0.0.0.0:8080", "/opt/bench/index.php"]
