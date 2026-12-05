# PDF/UA-2 verification

Run the independent machine checks for the production entry points:

```sh
python3 bench/pdf-profiles/check-native.py target/release/pressjet
python3 bench/pdf-profiles/check-native.py target/release/pressjet --check-readers
```

The suite renders native JSON and HTML fixtures with multiple pages, repeated heading titles,
figures, lists, tables, quotations and links. It uses a pinned veraPDF image and also checks
rejection of a missing alternative description, a destination on a non-heading node and
incompatible profile combinations. A page of gradient backgrounds, a page of box shadows and a
page of native SVG (gradients, clip paths, a used symbol and text) are validated against
PDF/A-2b and PDF/UA-1. The reader checks use the MuPDF and PDFium Python
packages to verify bookmarks, links and the bounds of tagged images. Machine validation is complemented by human reading-order and assistive-technology review.
[veraPDF validation](https://docs.verapdf.org/validation/)

## Original writer experiment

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
paragraph. The native writer now emits namespaces and structure destinations. The test above covers
the current profile. Interactive fields use default PDF output.
[PDF Association](https://pdfa.org/wtpdf/) · [veraPDF validation](https://docs.verapdf.org/validation/)
