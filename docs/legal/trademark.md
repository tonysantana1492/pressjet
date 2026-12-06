# "Pressjet" name clearance

> Preliminary search done on 28 November 2026, without a lawyer. It is not a clearance opinion. A
> US trademark attorney should review it before filing.

## Summary

- **No one has registered or applied for "PRESSJET" as a word mark** at the USPTO, nor at the EU and
  national offices that TMview covers.
- The package and GitHub names were free on the search date; the crates.io, npm and PyPI names are now used by this project's published packages. **pressjet.com and pressjet.io are taken.**
- The main risk comes from marks with the same words in printing machinery, especially
  Fujifilm's pending **JET PRESS** application, which also covers class 9.
- Recommendation: file at the USPTO in classes 9 and 42, describing the goods as PDF document
  software rather than "printing", after a short opinion from an attorney on the Fujifilm conflict.

## Registers searched

| Register | Search | Result |
| --- | --- | --- |
| USPTO (tmsearch.uspto.gov) | `pressjet` | No results. The same search for MEMJET returns 5, which confirms the search works |
| USPTO | `press jet` | 12,228 marks with either word; the relevant ones are below |
| TMview (EU, EUIPO, the national offices and WIPO Madrid) | `pressjet`, fuzzy | 43 similar marks; none is PRESSJET |
| WIPO Global Brand Database | `pressjet` | Not completed: the site did not respond to automated use. Mostly covered by TMview |
| Web | "PressJet" trademark | A 2006 Scitex/Kodak product bulletin calls "Pressjet-W" a trademark (an inkjet printing product). No live registration was found |

## Marks to watch

| Mark | Owner | Office | Classes | Status | Risk |
| --- | --- | --- | --- | --- | --- |
| JET PRESS (serial 50113760) | FUJIFILM Corporation | USPTO | 7, 9 | Live, pending | **Medium-high.** Same two words, reversed, and class 9 overlaps. Fujifilm sells the Jet Press line of digital inkjet presses |
| JET PRESS (serial 76089129) | W+D North America | USPTO | 7 | Live, registered | Low-medium. Printing machines only |
| TRUEPRESS JET (serial 97817131) | SCREEN Holdings | USPTO | 7 | Live, registered | Low. Machinery |
| PRESSAJET (serial 99808306) | An individual applicant | USPTO | 7 | Filed 06/05/2026 | Low. Machines, but almost the same name: watch for an extension to class 9 |
| XPRESSJET 29' (2026-695130) | Sersim İç ve Dış Ticaret | Türkiye | 7 | Filed 17/09/2026 | Low. Machinery, not in the US |
| PressNet (DPMA 3020090623783 and variants) | — | Germany | 7, 9, 16, 42 | Expired | None. Expired |
| JET (various, classes 9 and 42) | Jet Technologies LLC and others | USPTO | 9, 42 | Some live | Low. "JET" alone is a weak, crowded element |

Several marks in the results combine "PRESS" with something else: PRESSNET (Nikon, Japan, classes
38 and 42), PRESSIJET and PRESSJE. None is in software for documents in the US.

## Names and domains

| Item | Status |
| --- | --- |
| crates.io `pressjet`, npm `pressjet`, PyPI `pressjet` | Free on the search date. Now used by this project's published packages ([release notes](../release-notes.md)) |
| Packagist `pressjet/pressjet` | Free on the search date |
| GitHub `pressjet` (org or user) | Free. Create the organization |
| pressjet.dev, pressjet.app, pressjet.net | Free on the search date. pressjet.dev now serves this project's website, and the legal drafts use privacy@pressjet.dev |
| pressjet.com | Registered since 2004 and parked for sale on Afternic |
| pressjet.io | Registered by someone else, with no website (Hetzner DNS) |

## Why the Fujifilm mark matters

US examiners and courts compare the overall impression of the marks and how related the goods are.

- **The marks:** PRESSJET and JET PRESS use the same two words, reversed. That gives them a similar
  impression, even though they look and sound different.
- **The goods:** Pressjet's goods (software that generates PDF documents) are related to printing
  machines, but they are not the same.
- **The risk:** it grows if Pressjet is described as "printing" software, and if Fujifilm's class 9
  covers software or printing workflow.
- **What to check:** whether Fujifilm's application is allowed, and the exact goods in its class 9.

## Next steps

1. Create the GitHub organization if wanted. pressjet.dev and the crates.io, npm and PyPI package
   names are already in use by this project.
2. Ask a US trademark attorney for a clearance opinion on the Fujifilm JET PRESS conflict. A flat fee
   is typically a few hundred to about US$1,500.
3. If the opinion is positive, file at the USPTO on the Base application (US$350 per class):
   - **Class 9:** "Downloadable computer software for generating PDF documents from structured
     data and HTML; downloadable software development kits". The software is already in use
     (released on GitHub), so file on use, basis 1(a).
   - **Class 42:** "Software as a service (SaaS) featuring software for generating, signing and
     verifying PDF documents; providing temporary use of non-downloadable software for document
     generation". The hosted service is not yet launched, so file on intent to use, basis 1(b).
     Later, filing proof of use costs US$150 per class.
   - Use the USPTO ID Manual descriptions word for word, to avoid the US$200 per class free-form
     surcharge.
4. If you sell in the EU, extend the mark there within 6 months of the US filing to keep the US
   priority date: either through the Madrid Protocol, or by filing directly at the EUIPO (€850 for
   one class, €50 for the second).
5. Until it is registered, use "Pressjet™". Use ® only after registration.
6. In product copy, call Pressjet a document or PDF generation API. Avoid calling it a "printing"
   product.
