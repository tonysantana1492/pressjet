//! Factur-X invoice XML and the PDF/A-3 extension schema.

use krilla::embed::{AssociationKind, EmbeddedFile, MimeType};
use krilla::metadata::DateTime;
use lopdf::Document;

pub(super) const FILENAME: &str = "factur-x.xml";
const CII: &str = "urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100";
const RAM: &str =
    "urn:un:unece:uncefact:data:standard:ReusableAggregateBusinessInformationEntity:100";
const XMP_NS: &str = "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#";

pub(super) struct Profile {
    name: &'static str,
    relationship: AssociationKind,
}

pub(super) fn invoice(xml: &str, date: DateTime) -> Result<(Profile, EmbeddedFile), &'static str> {
    if xml.is_empty() || xml.len() > super::attachments::MAX_BYTES {
        return Err("facturX requires UTF-8 invoice XML within the 2 MiB associated file budget");
    }
    let error = "facturX requires well-formed CrossIndustryInvoice XML with a supported guideline";
    let xml_document = roxmltree::Document::parse(xml).map_err(|_| error)?;
    let root = xml_document.root_element();
    if !root.has_tag_name((CII, "CrossIndustryInvoice"))
        || !root.children().any(|node| node.has_tag_name((CII, "ExchangedDocument")))
        || !root.children().any(|node| node.has_tag_name((CII, "SupplyChainTradeTransaction")))
    {
        return Err(error);
    }

    let guideline = root
        .children()
        .find(|node| node.has_tag_name((CII, "ExchangedDocumentContext")))
        .and_then(|node| {
            node.children()
                .find(|node| node.has_tag_name((RAM, "GuidelineSpecifiedDocumentContextParameter")))
        })
        .and_then(|node| node.children().find(|node| node.has_tag_name((RAM, "ID"))))
        .and_then(|node| node.text())
        .map(str::trim)
        .ok_or(error)?;
    let (name, relationship) = match guideline {
        "urn:factur-x.eu:1p0:minimum" => ("MINIMUM", AssociationKind::Data),
        "urn:factur-x.eu:1p0:basicwl" => ("BASIC WL", AssociationKind::Data),
        "urn:cen.eu:en16931:2017#compliant#urn:factur-x.eu:1p0:basic" => {
            ("BASIC", AssociationKind::Alternative)
        }
        "urn:cen.eu:en16931:2017" => ("EN 16931", AssociationKind::Alternative),
        "urn:cen.eu:en16931:2017#conformant#urn:factur-x.eu:1p0:extended" => {
            ("EXTENDED", AssociationKind::Alternative)
        }
        _ => return Err(error),
    };
    let profile = Profile { name, relationship };
    let attachment = EmbeddedFile {
        path: FILENAME.into(),
        mime_type: MimeType::new("text/xml"),
        description: Some("Structured invoice data".into()),
        association_kind: profile.relationship,
        data: xml.as_bytes().to_vec().into(),
        modification_date: Some(date),
        compress: None,
        location: None,
    };
    Ok((profile, attachment))
}

pub(super) fn finish(bytes: &[u8], profile: Profile) -> Result<Vec<u8>, String> {
    let error = "Could not write Factur-X metadata into the PDF/A-3 invoice";
    let mut pdf = Document::load_mem(bytes).map_err(|_| error)?;
    let metadata = pdf
        .catalog()
        .and_then(|catalog| catalog.get(b"Metadata"))
        .and_then(lopdf::Object::as_reference)
        .map_err(|_| error)?;
    let stream =
        pdf.get_object_mut(metadata).and_then(lopdf::Object::as_stream_mut).map_err(|_| error)?;
    let xmp = stream.get_plain_content_with_limit(1 << 20).map_err(|_| error)?;
    let xmp = String::from_utf8(xmp).map_err(|_| error)?;
    let end = xmp.rfind("</rdf:RDF>").ok_or(error)?;
    if !xmp.contains("<pdfaid:part>3</pdfaid:part>") {
        return Err(error.into());
    }

    let mut properties = String::new();
    for (name, description) in [
        ("DocumentFileName", "The name of the embedded invoice XML"),
        ("DocumentType", "The type of document"),
        ("Version", "The version of the Factur-X metadata"),
        ("ConformanceLevel", "The profile of the invoice XML"),
    ] {
        properties.push_str(&format!(
            r#"<rdf:li rdf:parseType="Resource"><pdfaProperty:name>{name}</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>{description}</pdfaProperty:description></rdf:li>"#
        ));
    }
    const EXTENSION_NS: &str = "http://www.aiim.org/pdfa/ns/extension/";
    const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let schema = format!(
        r#"<rdf:li rdf:parseType="Resource" xmlns:pdfaSchema="http://www.aiim.org/pdfa/ns/schema#" xmlns:pdfaProperty="http://www.aiim.org/pdfa/ns/property#">
<pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>
<pdfaSchema:namespaceURI>{XMP_NS}</pdfaSchema:namespaceURI><pdfaSchema:prefix>fx</pdfaSchema:prefix>
<pdfaSchema:property><rdf:Seq>{properties}</rdf:Seq></pdfaSchema:property>
</rdf:li>"#
    );
    let packet = roxmltree::Document::parse(&xmp).map_err(|_| error)?;
    let existing = packet
        .descendants()
        .find(|node| node.has_tag_name((EXTENSION_NS, "schemas")))
        .and_then(|node| node.children().find(|bag| bag.has_tag_name((RDF, "Bag"))))
        .map(|bag| {
            let range = bag.range();
            xmp[range.clone()].rfind("</rdf:Bag>").map(|offset| range.start + offset).ok_or(error)
        })
        .transpose()?;
    let identification = format!(
        r#"<rdf:Description rdf:about="" xmlns:fx="{XMP_NS}">
<fx:DocumentType>INVOICE</fx:DocumentType><fx:DocumentFileName>{FILENAME}</fx:DocumentFileName>
<fx:Version>1.0</fx:Version><fx:ConformanceLevel>{}</fx:ConformanceLevel>
</rdf:Description>"#,
        profile.name,
    );
    let mut xmp = xmp;
    xmp.insert_str(end, &identification);
    if let Some(position) = existing {
        xmp.insert_str(position, &schema);
    } else {
        xmp.insert_str(end, &format!(
            r#"<rdf:Description rdf:about="" xmlns:pdfaExtension="{EXTENSION_NS}"><pdfaExtension:schemas><rdf:Bag>{schema}</rdf:Bag></pdfaExtension:schemas></rdf:Description>"#
        ));
    }
    stream.set_plain_content(xmp.into_bytes());
    let mut result = Vec::new();
    pdf.save_to(&mut result).map_err(|_| error)?;
    Ok(result)
}
