import { PressJet, type OpenPdf } from "@pressjet/wasm-browser";

const bytes: Uint8Array = await PressJet.html("<p>Invoice</p>");
const pdf: OpenPdf = await PressJet.open(bytes);
const result: Uint8Array = await pdf.fillForm({approved:true}).optimize().save();
const metadata = (await (await PressJet.open(result)).inspect()).metadata;
console.log(metadata.title);
// @ts-expect-error PDF field values do not accept arbitrary objects.
pdf.fillForm({approved:{value:true}});
