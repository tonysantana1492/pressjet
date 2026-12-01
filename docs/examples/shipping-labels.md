# Shipping and dispatch labels

This example creates a separate dispatch label for each record. Use it when a batch should produce one page per destination.

![Preview of a PressJet dispatch label](../agents/examples/previews/dispatch.png)

## Render the labels

Save [dispatch-slips.json](../../sdks/typescript/templates/dispatch-slips.json) and [dispatch.data.json](../agents/examples/dispatch.data.json) together. In GitHub, use the raw download button to save the template JSON.

```bash
pressjet template check dispatch-slips.json dispatch.data.json
pressjet template render dispatch-slips.json dispatch.data.json labels.pdf
```

Open `labels.pdf` and verify that the two sample records appear on distinct pages. When adapting the example for an actual label printer, change the page dimensions to match its stock and confirm that scaling is disabled in your print settings. For machine-readable data, use the [barcode node](../verification.md#barcodes) and test with your scanner.
