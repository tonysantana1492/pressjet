// Package pressjet generates PDFs from HTML or a typed document tree through a PressJet server,
// renders stored templates singly or in batches, merges, overlays, rasterizes, encrypts and signs
// PDFs (PAdES B-B to B-LTA), produces PDF/A, PDF/UA and Factur-X output, and runs e-signature
// agreements stored in your own database.
//
// It offers two things:
//
//   - Builders ([Document], [Page], [View], [Text], [Image], [Barcode], [SVG], [Field], [Table],
//     [Chart], [PageNumber]) that make a document tree without writing JSON, plus [Flow] for the
//     draw operation.
//   - A [Client] that sends requests to a PressJet server and turns answers into values and
//     refusals into a typed [*Error].
//
// Every client method takes a [context.Context] first. The context's deadline and cancellation
// apply on top of the client timeout, so a shorter deadline wins.
//
// The package uses only the Go standard library.
//
// Documentation: https://pressjet.dev/docs/sdks/go/
package pressjet

// Version is the version of this SDK, sent in the User-Agent header as pressjet-go/<Version>.
const Version = "0.1.0-beta.10"
