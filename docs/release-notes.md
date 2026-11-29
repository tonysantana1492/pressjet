## Native templates in Pressjet Beta 3

Check a v1 template against JSON data with `pressjet template check TEMPLATE DATA`. Generate its PDF with `pressjet template render TEMPLATE DATA OUTPUT.pdf`. The CLI expands text fields, nested repetitions, embedded images and barcodes within bounded work and size limits, then passes the layout directly to the engine.

Install `pressjet@0.1.0-beta.3` with npm or `pressjet==0.1.0b3` with pip on Linux x86-64 or ARM64. The example invoice flows 24 items onto two pages. The CLI and server now round JSON decimals to the nearest binary64 value, which can affect inputs near a rounding boundary.

[Multipage invoice](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.3/docs/agents/templates.md) · [Installation guide](https://github.com/tonysantana1492/pressjet/blob/v0.1.0-beta.3/docs/beta.md)
