// Package pressjet is the official Go SDK for Pressjet, an open PDF rendering service.
//
// It offers two things:
//
//   - Builders ([Document], [Page], [View], [Text], [Image], [Barcode], [Table], [Chart], [PageNumber])
//     that make a document tree without writing JSON, plus [Flow] for the draw operation.
//   - A [Client] that sends requests to a Pressjet server and turns answers into values and
//     refusals into a typed [*Error].
//
// Every client method takes a [context.Context] first. The context's deadline and cancellation
// apply on top of the client timeout, so a shorter deadline wins.
//
// The package uses only the Go standard library.
package pressjet

// Version is the version of this SDK, sent in the User-Agent header as pressjet-go/<Version>.
const Version = "0.1.0-beta.9"
