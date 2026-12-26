FROM composer:2@sha256:5b2137f112f939a92788ceb5e55f54859d9dbf467a44037cf7760bdda949f365 AS dependencies
WORKDIR /opt/bench
COPY dompdf/composer.json dompdf/composer.lock ./
RUN composer install --no-dev --no-interaction --no-progress --classmap-authoritative

FROM php:8.6-cli@sha256:a0db6ef9e38b73a8f87ea30c1797bbb7425f4213488c98d43a25d989916b0a50
COPY --from=dependencies /opt/bench/vendor /opt/bench/vendor
COPY dompdf_server.php /opt/bench/index.php
USER nobody
ENTRYPOINT ["php", "-d", "memory_limit=900M", "-S", "0.0.0.0:8080", "/opt/bench/index.php"]
