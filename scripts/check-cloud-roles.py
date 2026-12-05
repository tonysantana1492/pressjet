#!/usr/bin/env python3
"""Exercise the Cloud witness, reader and final-copy invitation permissions."""
import argparse
import base64
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import os
import re
import runpy
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
NATIVE = CLOUD["FIXTURES"]
call, process, send = (CLOUD[name] for name in ("call", "process", "send"))
INVITE, ENVELOPES = (CLOUD[name] for name in ("INVITE", "ENVELOPES"))
EMAILS = {role: f"{role}@example.test" for role in ("cliente", "empresa", "witness", "reader", "records")}


def prepare(url, sender):
    template = call(url, sender, "GET", "/cloud/v1/templates")[0]
    request = {"templateId": template["id"], "templateSha256": template["sha256"]}
    first = send(url, sender, "/cloud/v1/documents:render",
                 request | {"data": {"clausulas": "Terms for two signers."}}, "roles-main")
    original = call(url, sender, "GET", first["pdfUrl"])
    witness_fields = [
        {"anchorId": "witness-mark", "role": "witness", "mark": "signature",
         "page": 1, "x": 35, "y": 360, "width": 190, "height": 24},
        {"anchorId": "witness-name", "role": "witness", "mark": "signerName",
         "page": 1, "x": 35, "y": 410, "width": 190, "height": 24},
    ]
    attachment = send(url, sender, "/cloud/v1/documents", {
        "pdf": base64.b64encode(original).decode(), "fields": witness_fields,
    }, "roles-witness-fields")
    recipients = [
        {"role": "cliente", "kind": "signer", "stage": 1},
        {"role": "empresa", "kind": "signer", "stage": 1},
        {"role": "witness", "kind": "witness", "stage": 2},
        {"role": "reader", "kind": "reader", "stage": 1},
        {"role": "records", "kind": "cc"},
    ]
    body = {"documents": [CLOUD["reference"](doc) for doc in (first, attachment)],
            "recipients": [item | {"email": EMAILS[item["role"]]} for item in recipients]}
    return body, original, request


def decision(view, action="accept"):
    return {"revisionId": view["revisionId"], "pdfSha256": view["pdfSha256"],
            "action": action, "consent": action == "accept",
            "name": {"cliente": "Casey Client", "empresa": "Emery Company",
                     "witness": "Wren Witness"}.get(view["role"], "Reader"),
            "priorAcceptanceId": (view["priorAcceptance"] or {}).get("receiptId"),
            "consentVersion": view["consentVersion"]}


def check_manual(binary, env, worker, sender, other, out):
    with process(binary, "serve", env, out) as url:
        body, original, template = prepare(url, sender)
        roles = body["recipients"]
        for index, invalid in [(2, roles[2] | {"stage": 1}), (3, roles[3] | {"stage": 3}),
                               (4, roles[4] | {"stage": 2})]:
            amended = roles[:index] + [invalid] + roles[index + 1:]
            response = send(url, sender, ENVELOPES, body | {"recipients": amended}, f"invalid-{index}", 422)
            assert response["error"]["code"] == "signing_stages_invalid"
        template_roles = [{key: value for key, value in role.items() if key != "email"} for role in roles]
        template_path = "/cloud/v1/envelope-templates/with-witness/versions"
        template_body = template | {"roles": template_roles, "additionalDocuments": body["documents"][1:]}
        invalid_template = template_body | {"roles": template_roles[:2] + [
            template_roles[2] | {"stage": 1}, *template_roles[3:]]}
        call(url, sender, "POST", template_path, invalid_template, expected=400)
        call(url, sender, "POST", template_path, template_body, expected=201)
        operation = send(url, sender, ENVELOPES + ":generate-and-send", {
            "envelopeTemplate": {"id": "with-witness", "version": 1},
            "variables": {"clausulas": "Generated with reader and witness."},
            "recipients": [{key: role_item[key] for key in ("role", "email")} for role_item in roles],
        }, "roles-from-template", 202)
        generated = CLOUD["until_ready"](url, sender, operation["location"])["result"]["envelopeId"]
        tracking = call(url, sender, "GET", f"{ENVELOPES}/{generated}")
        assert [actor["kind"] for actor in tracking["participants"]] == ["signer", "signer", "witness", "reader", "cc"]
        sent = send(url, sender, ENVELOPES, body, "manual")
        path = f"{ENVELOPES}/{sent['envelopeId']}"
        duplicates = call(url, sender, "POST", path + "/duplicate", expected=201)["contents"]["recipients"]
        assert [(item["kind"], item["stage"]) for item in duplicates] == [
            ("signer", 1), ("signer", 1), ("witness", 2), ("reader", 1), ("cc", 0)]
        call(url, other, "GET", path, expected=404)
        initial = CLOUD["active"](url, sender, path, ["cliente", "empresa", "reader"])
        reader = initial["reader"]
        view = call(url, reader, "GET", INVITE)
        assert view["kind"] == "reader" and view["consent"] is None and view["priorAcceptance"] is None
        assert all(not item["fields"] for item in view["documents"])
        assert call(url, reader, "GET", INVITE + "/documents/2/original") == original
        for action in ("accept", "decline"):
            reply = call(url, reader, "POST", INVITE, decision(view, action), expected=403)
            assert reply["error"]["code"] == "recipient_read_only"
        call(url, reader, "GET", INVITE + "/documents/2/pdf", expected=404)

        receipts = []
        for role in ("cliente", "empresa"):
            token = initial[role]
            payload = decision(call(url, token, "GET", INVITE))
            receipts.append(call(url, token, "POST", INVITE, payload))
        waiting = CLOUD["active"](url, sender, path, ["witness", "reader"])
        witness = waiting["witness"]
        view = call(url, witness, "GET", INVITE)
        assert view["kind"] == "witness" and view["consentVersion"] == "pressjet-witness-en-v1"
        assert not view["documents"][0]["fields"] and len(view["documents"][1]["fields"]) == 2
        payload = decision(view)
        call(url, witness, "POST", INVITE, payload | {"consentVersion": "pressjet-en-v1"}, expected=422)
        receipt = call(url, witness, "POST", INVITE, payload)
        receipts.append(receipt)
        assert receipt["priorAcceptanceId"] == receipts[1]["receiptId"]
        assert receipt["fieldValues"][0]["value"] == "Wren Witness"
        assert call(url, witness, "POST", INVITE, payload) == receipt
        assert call(url, sender, "GET", path)["status"] == "finalizing"
        with process(binary, "worker", worker, out):
            CLOUD["until_ready"](url, sender, path)
            records = CLOUD["active"](url, sender, path, ["records"])["records"]
            view = call(url, records, "GET", INVITE)
            assert view["kind"] == "cc" and view["priorAcceptance"] is None and view["status"] == "available"
            for token in (reader, records):
                assert call(url, token, "GET", INVITE + "/documents/2/pdf") == call(
                    url, sender, "GET", path + "/documents/2/pdf")
                assert call(url, token, "GET", "/v1/signing/invitation/pdf").startswith(b"%PDF-")
                for name in ("evidence", "certificate"):
                    call(url, token, "GET", INVITE + "/" + name, expected=404)
                    call(url, token, "GET", "/v1/signing/invitation/" + name, expected=404)
            call(url, records, "GET", INVITE + "/documents/1/original", expected=404)
            call(url, records, "GET", "/v1/signing/invitation/original", expected=404)
            call(url, records, "POST", INVITE, decision(view), expected=403)
            (out / "bundle.p7m").write_bytes(call(url, sender, "GET", path + "/evidence"))
            for position in (1, 2):
                (out / f"original-{position}.pdf").write_bytes(original)
                (out / f"signed-{position}.pdf").write_bytes(call(url, sender, "GET", f"{path}/documents/{position}/pdf"))
            (out / "certificate.pdf").write_bytes(call(url, sender, "GET", path + "/certificate"))
            manifest = json.loads(CLOUD["openssl"](out, "cms", "-verify", "-binary", "-inform", "DER",
                                                    "-purpose", "any", "-CAfile", "cert.pem",
                                                    "-in", "bundle.p7m").stdout)
            assert manifest["acceptances"] == receipts
            extracted = subprocess.check_output(["pdftotext", out / "signed-2.pdf", "-"], text=True)
            assert extracted.count("Wren Witness") == 2
            assert "Witnessed" in subprocess.check_output(["pdftotext", out / "certificate.pdf", "-"], text=True)
    return body


def check_mail(binary, env, worker, sender, out, body):
    env = env | {"PRESSJET_SIGNING_EMAIL": "local"}
    recipients = body["recipients"][:-1] + [body["recipients"][-1] | {"auth": "email_otp"}]
    with process(binary, "serve", env, out) as url, NATIVE["inbox"]() as inbox:
        with process(binary, "mail", NATIVE["mail_environment"](env, url, inbox), out):
            sent = send(url, sender, ENVELOPES, body | {"recipients": recipients}, "role-mail")
            path = f"{ENVELOPES}/{sent['envelopeId']}"
            ui = f"http://{url[0]}:{url[1]}/sign"
            initial = {}
            for _ in range(3):
                message = inbox.messages.get(timeout=15)
                email = message["To"].addresses[0].addr_spec
                subject = "Agreement ready for review" if email == EMAILS["reader"] else "Agreement ready for your signature"
                assert str(message["Subject"]) == subject
                initial[email] = re.search(re.escape(ui) + r"#([A-Za-z0-9_-]{43})", message.get_content()).group(1)
            assert initial.keys() == {EMAILS[role] for role in ("cliente", "empresa", "reader")}
            inbox.quiet()
            for role in ("cliente", "empresa"):
                token = initial[EMAILS[role]]
                call(url, token, "POST", INVITE, decision(call(url, token, "GET", INVITE)))
            witness = inbox.token(EMAILS["witness"], "Agreement ready for you to witness", ui)
            inbox.quiet()
            call(url, witness, "POST", INVITE, decision(call(url, witness, "GET", INVITE)))
            with process(binary, "worker", worker, out):
                CLOUD["until_ready"](url, sender, path)
                finals = inbox.tokens(set(EMAILS.values()), "Your signed agreement is ready", ui)
                records = finals[EMAILS["records"]]
                call(url, records, "GET", INVITE, expected=403)
                call(url, records, "POST", INVITE + "/challenge", expected=202)
                code_mail = inbox.messages.get(timeout=15)
                assert code_mail["To"].addresses[0].addr_spec == EMAILS["records"]
                code = re.search(r"\b[0-9]{8}\b", code_mail.get_content()).group()
                proof = call(url, records, "POST", INVITE + "/challenge/verify", {"code": code})["accessToken"]
                headers = {"X-PressJet-Access": proof}
                assert call(url, records, "GET", INVITE + "/documents/2/pdf", headers=headers).startswith(b"%PDF-")
                call(url, records, "GET", INVITE + "/documents/2/original", headers=headers, expected=404)


def check_delegation(binary, env, sender, out, documents):
    env = env | {"PRESSJET_SIGNING_EMAIL": "local"}
    recipients = [
        {"role": "cliente", "kind": "signer", "email": "delegator@example.test", "stage": 1,
         "auth": "email_otp", "delegationAllowed": True},
        {"role": "empresa", "kind": "signer", "email": "other-signer@example.test", "stage": 1},
    ]
    path = INVITE + "/delegate"
    with process(binary, "serve", env, out) as url, NATIVE["inbox"]() as inbox:
        bad = [recipients[0] | {"auth": "link"}, recipients[1]]
        invalid = send(url, sender, ENVELOPES, {"documents": documents, "recipients": bad}, "bad-delegation", 422)
        assert invalid["error"]["code"] == "invalid_delegation_policy"
        with process(binary, "mail", NATIVE["mail_environment"](env, url, inbox), out):
            sent = send(url, sender, ENVELOPES, {"documents": documents, "recipients": recipients}, "delegation")
            envelope = f"{ENVELOPES}/{sent['envelopeId']}"
            original = "delegator@example.test"
            replacement = "replacement@example.test"
            ui = f"http://{url[0]}:{url[1]}/sign"
            subject = "Agreement ready for your signature"
            tokens = inbox.tokens({original, recipients[1]["email"]}, subject, ui)
            previous = tokens[original]
            new_assignment = {"email": replacement}
            error = call(url, tokens[recipients[1]["email"]], "POST", path, new_assignment, expected=403)
            assert error["error"]["code"] == "delegation_not_allowed"
            call(url, previous, "POST", path, new_assignment, expected=403)

            def verify_email(token, address):
                call(url, token, "POST", INVITE + "/challenge", expected=202)
                message = inbox.messages.get(timeout=15)
                assert message["To"].addresses[0].addr_spec == address
                code = re.search(r"\b[0-9]{8}\b", message.get_content()).group()
                return {"X-PressJet-Access": call(url, token, "POST", INVITE + "/challenge/verify",
                                                  {"code": code})["accessToken"]}

            previous_proof = verify_email(previous, original)
            view = call(url, previous, "GET", INVITE, headers=previous_proof)
            assert view["delegationAllowed"]
            call(url, previous, "POST", path, {"email": recipients[1]["email"]}, 400, previous_proof)
            call(url, previous, "POST", path, {"email": original.upper()}, 400, previous_proof)
            with ThreadPoolExecutor(max_workers=2) as threads:
                attempts = [threads.submit(NATIVE["exchange"], url, previous, "POST", path,
                                           new_assignment, previous_proof) for _ in range(2)]
                assert sorted(attempt.result()[0] for attempt in attempts) == [200, 404]
            call(url, previous, "POST", INVITE, decision(view), 404, previous_proof)
            call(url, previous, "GET", INVITE + "/documents/1/original", expected=404, headers=previous_proof)
            delegate = inbox.token(replacement, subject, ui)
            assert delegate != previous
            call(url, delegate, "GET", INVITE, expected=403, headers=previous_proof)
            new_proof = verify_email(delegate, replacement)
            view = call(url, delegate, "GET", INVITE, headers=new_proof)
            receipt = call(url, delegate, "POST", INVITE, decision(view), headers=new_proof)
            assert receipt["email"] == replacement and receipt["accessMethod"] == "invitation-link+email-otp"
            call(url, delegate, "POST", path, {"email": "third@example.test"}, 404, new_proof)
            events = call(url, sender, "GET", envelope + "/events")["events"]
            transfers = [event["data"] for event in events if event["type"] == "delegated"]
            assert transfers == [{"participantId": receipt["participantId"], "role": "cliente",
                                  "previousEmail": original, "email": replacement}]


def run(binary, db, out):
    (out / "templates").mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", out / "templates/servicio.template.json")
    env, sender, other = CLOUD["environment"](out, db)
    identity = CLOUD["identity"](out)
    worker = env | {"PRESSJET_SIGNING_P12_BASE64": identity, "PRESSJET_SIGNING_P12_PASSPHRASE": "local-fixture"}
    body = check_manual(binary, env, worker, sender, other, out)
    check_mail(binary, env, worker, sender, out, body)
    check_delegation(binary, env, sender, out, body["documents"][:1])
    print("Verified witness signatures, read-only access, final-copy delivery and OTP-verified delegation.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    database = os.environ["PRESSJET_SIGNING_DATABASE_URL"]
    if args.output:
        args.output.mkdir()
        run(args.binary.resolve(), database, args.output.resolve())
    else:
        with tempfile.TemporaryDirectory(prefix="pressjet-roles-") as out:
            run(args.binary.resolve(), database, Path(out))
