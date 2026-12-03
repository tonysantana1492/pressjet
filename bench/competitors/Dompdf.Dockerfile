FROM composer:2@sha256:5b2137f112f939a92788ceb5e55f54859d9dbf467a44037cf7760bdda949f365 AS dependencies
WORKDIR /opt/bench
COPY dompdf/composer.json dompdf/composer.lock ./
RUN composer install --no-dev --no-interaction --no-progress --classmap-authoritative

FROM php:8.4-cli@sha256:150f2510d8d74a01a9dffa2fcaf1ec59050b9b8d6cf5c29ffa32b668f4fa0f01
COPY --from=dependencies /opt/bench/vendor /opt/bench/vendor
COPY dompdf_server.php /opt/bench/index.php
USER nobody
ENTRYPOINT ["php", "-d", "memory_limit=900M", "-S", "0.0.0.0:8080", "/opt/bench/index.php"]
