# Shipping and dispatch labels

Generate one 105 × 148 mm label per package. This example uses two records with different destinations and route codes.

[Download the sample PDF](files/shipping-labels.pdf){ .pj-action .pj-action--primary download="shipping-labels.pdf" }

![Preview of the Box 41 dispatch label for Studio Four](files/shipping-label.png){ .pj-label-example }

## Render the labels

Save both files to the same folder, then run the commands from that folder.

[Download the template](files/shipping-labels.template.json){ .pj-action download="shipping-labels.template.json" }
[Download the sample data](files/shipping-labels.data.json){ .pj-action download="shipping-labels.data.json" }

~~~bash
pressjet template check shipping-labels.template.json shipping-labels.data.json
pressjet template render shipping-labels.template.json shipping-labels.data.json labels.pdf
~~~

Open labels.pdf and check that Box 41 and Box 42 are on separate pages. Match the template dimensions to your label stock and select **Actual size** when printing. For machine-readable tracking, add a [barcode node](../verification.md#barcodes) and test the printed label with your scanner.
