# PDF/UA-2 writer experiment

Post [the fixture](ua2-source.request.json) to `/v1/html` on a local PressJet server. Save the
PDF/UA-1 response as `ua1.pdf`. The experiment requires pypdf 7.2.0 and veraPDF 1.30.4.

```sh
python3 bench/pdf-profiles/ua2-prototype.py ua1.pdf ua2.pdf
python3 bench/pdf-profiles/ua2-prototype.py ua1.pdf page-destination.pdf --page-destination
verapdf --flavour ua2 ua2.pdf
verapdf --flavour ua2 page-destination.pdf
```

The first output passed the automated profile. The second failed ISO 14289-2 clause 8.8 because
its bookmark resolves to a page object. The experiment is restricted to one heading and one
paragraph. Production support requires writer changes for namespaces and structure destinations,
fixtures for links, tables, figures and widgets, and human review with assistive technology.
[PDF Association](https://pdfa.org/wtpdf/) · [veraPDF validation](https://docs.verapdf.org/validation/)
