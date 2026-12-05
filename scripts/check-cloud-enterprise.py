#!/usr/bin/env python3
"""Exercise the large-envelope, confirmed-identity and independently verified audit flows."""
import argparse
import base64
import hashlib
import hmac
import json
import os
from pathlib import Path
import re
import runpy
import secrets
import socket
import subprocess
import sys
import tempfile
import time

SCRIPTS = Path(__file__).resolve().parent
GOV = runpy.run_path(str(SCRIPTS / "check-cloud-governance.py"))
CLOUD, TEAM, NATIVE = GOV["TEAM"]["CLOUD"], GOV["TEAM"], GOV["NATIVE"]
call, process = GOV["call"], GOV["process"]
BASE = "/cloud/v1"
AUDIT = BASE + "/security/audit"


def pdf_with_padding(size):
    data = bytearray(b"%PDF-1.4\n")
    offsets = []
    content = b"q Q\n" + b" " * size
    objects = (
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << >> /Contents 4 0 R >>",
        f"<< /Length {len(content)} >>\nstream\n".encode() + content + b"\nendstream",
    )
    for number, body in enumerate(objects, 1):
        offsets.append(len(data))
        data.extend(f"{number} 0 obj\n".encode() + body + b"\nendobj\n")
    xref = len(data)
    data.extend(b"xref\n0 5\n0000000000 65535 f \n")
    for offset in offsets:
        data.extend(f"{offset:010d} 00000 n \n".encode())
    data.extend(f"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode())
    return data


def large_packet(binary, url, owner, out, env, verify_evidence):
    pdf = pdf_with_padding(21 * 1024 * 1024)
    roles = [f"signer-{index:03d}" for index in range(128)]
    receipt = call(url, owner, "POST", BASE + "/documents",
                   {"pdf": base64.b64encode(pdf).decode(),
                    "fields": [{"anchorId": role, "role": role, "page": 1,
                                "x":30 + (index % 5) * 112, "y":20 + (index // 5) * 28,
                                "width":105,"height":22} for index, role in enumerate(roles)]},
                   201, {"Idempotency-Key":"large-source"})
    reference = {"revisionId":receipt["revisionId"],"pdfSha256":receipt["pdfSha256"]}
    assert receipt["pdfSha256"] == hashlib.sha256(pdf).hexdigest()
    sending = {"documents":[reference],"recipients":[
        {"role":role,"email":f"{role}@example.test","kind":"signer","stage":index + 1}
        for index,role in enumerate(roles)
    ]}
    too_many = sending | {"recipients":sending["recipients"] + [
        {"role":"overflow","email":"overflow@example.test","kind":"cc"}
    ]}
    response = call(url, owner, "POST", BASE + "/envelopes", too_many, 422, {"Idempotency-Key":"overflow"})
    assert response["error"]["details"]["max"] == 128, response
    envelope = call(url, owner, "POST", BASE + "/envelopes", sending, 201, {"Idempotency-Key":"large"})
    route = BASE + "/envelopes/" + envelope["envelopeId"]
    previous = None
    for role in roles:
        token = CLOUD["active"](url, owner, route, [role])[role]
        view = call(url,token,"GET",BASE+"/invitation")
        receipt = call(url,token,"POST",BASE+"/invitation",{
            "revisionId":view["revisionId"],"pdfSha256":view["pdfSha256"],"action":"accept",
            "name":"Signer Example", "consent":True,"consentVersion":view["consentVersion"],
            "priorAcceptanceId":previous,
        })
        previous = receipt["receiptId"]
    worker = env | {"PRESSJET_SIGNING_P12_BASE64":CLOUD["identity"](out),
                    "PRESSJET_SIGNING_P12_PASSPHRASE":"local-fixture"}
    with process(binary,"worker",worker,out):
        for _ in range(180):
            if call(url,owner,"GET",route)["status"] == "available":
                break
            time.sleep(.1)
        else:
            raise AssertionError("Large sequential envelope did not publish")
        signed_pdf = call(url, owner, "GET", route + "/documents/1/pdf")
        assert signed_pdf.startswith(b"%PDF-")
        if verify_evidence:
            signed = out / "large-signed.pdf"
            evidence = out / "large-evidence.p7m"
            original = out / "large-original.pdf"
            signed.write_bytes(signed_pdf)
            evidence.write_bytes(call(url, owner, "GET", route + "/evidence"))
            original.write_bytes(pdf)
            proof = subprocess.check_output([
                sys.executable, SCRIPTS / "verify_signing_agreement.py", signed, evidence,
                "--trust-anchor", out / "cert.pem", "--original", original,
            ])
            assert json.loads(proof)["accepted"]


def totp(seed, step):
    mac = hmac.digest(base64.b32decode(seed), step.to_bytes(8,"big"),"sha1")
    offset = mac[-1] & 15
    return str((int.from_bytes(mac[offset:offset + 4],"big") & 0x7fffffff) % 1000000).zfill(6)


def confirmed_signer(url, owner):
    member = TEAM["add"](url,owner,"confirmed-actor","Ada Confirmed","viewer")
    browser = TEAM["redeem"](url,TEAM["ticket"](url,owner,member),"viewer")
    factor = BASE + "/security/authenticator"
    seed = call(url,"","POST",factor,headers=browser)["secret"]
    code = totp(seed,int(time.time())//30 - 1)
    call(url,"","POST",factor+"/verify",{"code":code},headers=browser)
    identity = {"memberId":member["id"],"email":"confirmed@example.test"}
    call(url,owner,"PUT",BASE+"/security/regulated-signers",identity)
    return browser, identity, seed


def protected_record(url, owner, outsider, mailbox, origin):
    browser, identity, seed = confirmed_signer(url, owner)
    draft = CLOUD["contents"](url,owner,1)
    participants = draft["recipients"]
    participants[0].update(identity | {"signatureMeaning":"authorship"})
    # Make two confirmed accounts so the reference contract can keep both signature fields.
    extra = TEAM["add"](url,owner,"confirmed-company","Company Reviewer","viewer")
    collaborator = TEAM["redeem"](url,TEAM["ticket"](url,owner,extra),"viewer")
    factor = BASE + "/security/authenticator"
    seed2 = call(url,"","POST",factor,headers=collaborator)["secret"]
    call(url,"","POST",factor+"/verify",{"code":totp(seed2,int(time.time())//30 - 1)},headers=collaborator)
    second = {"memberId":extra["id"],"email":"company-confirmed@example.test"}
    call(url,owner,"PUT",BASE+"/security/regulated-signers",second)
    participants[1].update(second | {"signatureMeaning":"responsibility"})
    draft["regulatedRecords"] = True
    sent = call(url,owner,"POST",BASE+"/envelopes",draft,201,{"Idempotency-Key":"regulated"})
    invite = BASE + "/invitation"
    previous = None
    for cookie, person_seed, name, purpose in [(browser,seed,"Ada Confirmed","authorship"),
                                                 (collaborator,seed2,"Company Reviewer","responsibility")]:
        message = mailbox.messages.get(timeout=15)
        token = re.search(re.escape(origin)+r"/sign#(v3_[A-Za-z0-9_-]{43})",message.get_content())[1]
        rejected = call(url,token,"GET",invite,expected=403)
        assert rejected["error"]["code"] == "regulated_signer_session_required"
        view = call(url,token,"GET",invite,headers=cookie)
        assert view["regulatedRecords"] and view["signatureMeaning"] == purpose
        proposal = {"revisionId":view["revisionId"],"pdfSha256":view["pdfSha256"],"action":"accept",
                    "name":name,"consent":True,"consentVersion":view["consentVersion"],
                    "priorAcceptanceId":previous,"signatureMeaning":purpose}
        response = call(url,token,"POST",invite,proposal,403,cookie)
        assert response["error"]["code"] == "regulated_authenticator_required"
        decision = response["error"]["details"]["decisionSha256"]
        fresh = totp(person_seed,int(time.time())//30)
        call(url,token,"POST",invite+"/decision-authenticator",{"code":fresh,"decisionSha256":decision},headers=cookie)
        call(url,token,"POST",invite,proposal | {"name":"Mismatch"},403,cookie)
        receipt = call(url,token,"POST",invite,proposal,headers=cookie)
        assert receipt["signatureMeaning"] == purpose and receipt["regulatedRecords"]
        assert receipt["verifiedDecisionSha256"] == decision
        previous = receipt["receiptId"]
    return sent["envelopeId"]


def audit(url, owner, outsider, reader, out):
    exporter = runpy.run_path(str(SCRIPTS / "pressjet-cloud-audit.py"))
    verify = exporter["verified_entries"]
    first = call(url,owner,"GET",AUDIT)
    scoped = call(url,reader,"GET",AUDIT)
    assert scoped["project"] == first["project"] and scoped["entries"] == first["entries"]
    call(url,reader,"GET",BASE+"/envelopes",expected=403)
    call(url,reader,"GET",BASE+"/team/members",expected=403)
    unrelated = call(url,outsider,"GET",AUDIT)
    assert unrelated["project"] != first["project"]
    pos, sha, entries = verify(first,first["project"],0,exporter["GENESIS"])
    collected = entries[:]
    while pos < first["checkpoint"]["position"]:
        page = call(url,owner,"GET",AUDIT+"?after="+str(pos))
        pos,sha,entries=verify(page,page["project"],pos,sha)
        collected.extend(entries)
    assert any(event["event"]=="regulated_identity_confirmed" for event in collected)
    assert any(event["event"]=="published" for event in collected)
    changed = json.loads(json.dumps(first))
    changed["entries"][0]["entry"] += " "
    try:
        verify(changed,first["project"],0,exporter["GENESIS"])
    except ValueError:
        pass
    else:
        raise AssertionError("Audit verification accepted a modified entry")

    checkpoint = out / "audit-checkpoint.json"
    command = [sys.executable, SCRIPTS / "pressjet-cloud-audit.py",
               "--origin", f"http://{url[0]}:{url[1]}", "--workspace", first["project"],
               "--checkpoint", checkpoint]
    environment = os.environ | {"PRESSJET_AUDIT_API_KEY": reader}
    events = [json.loads(line) for line in subprocess.check_output(command, env=environment).splitlines()]
    assert len(events) == len(collected)
    assert json.loads(checkpoint.read_bytes())["sha256"] == sha
    assert subprocess.check_output(command, env=environment) == b""


def run(binary, database, out, verify_evidence):
    env, owner, outsider, _, grants = TEAM["fixture"](out,database)
    reader = "pj_sk_" + secrets.token_urlsafe(32)
    keys = Path(env["PRESSJET_API_KEYS_FILE"])
    entries = json.loads(keys.read_bytes())
    entries["keys"].append({"id":"siem", "operations":[], "signVerificationCodes":False,
                            "hash":"sha256:" + hashlib.sha256(reader.encode()).hexdigest()})
    keys.write_text(json.dumps(entries))
    env["PRESSJET_CLOUD_AUDIT_READERS"] = json.dumps({"siem":grants["first"]["project"]})
    with process(binary,"serve",env,out) as url:
        large_packet(binary, url, owner, out, env, verify_evidence)
    with socket.socket() as reserved:
        reserved.bind(("127.0.0.1",0))
        port=reserved.getsockname()[1]
    origin=f"http://127.0.0.1:{port}"
    env.update(PRESSJET_PORT=str(port), PRESSJET_SIGNING_PANEL_ORIGIN=origin,
               PRESSJET_SIGNING_ORIGIN=origin,PRESSJET_SIGNING_EMAIL="local")
    worker=env | {"PRESSJET_SIGNING_P12_BASE64":base64.b64encode((out/"signer.p12").read_bytes()).decode(),
                  "PRESSJET_SIGNING_P12_PASSPHRASE":"local-fixture"}
    with NATIVE["inbox"]() as mailbox:
        env["PRESSJET_SIGNING_SMTP_PORT"]=str(mailbox.server_address[1])
        with process(binary,"serve",env,out) as url, process(binary,"mail",env,out):
            envelope=protected_record(url,owner,outsider,mailbox,origin)
            with process(binary,"worker",worker,out):
                CLOUD["until_ready"](url,owner,BASE+"/envelopes/"+envelope)
            data=call(url,owner,"POST",BASE+"/privacy/subjects:export",{"email":"confirmed@example.test"})
            entry=next(row for row in data["entries"] if row["envelopeId"]==envelope)
            assert not entry["eligibleForErasure"]
            call(url,owner,"POST",BASE+"/privacy/requests",
                 {"participantId":entry["participantId"],"expectedEmail":entry["email"]},409)
            duplicate = call(url,owner,"POST",BASE+"/envelopes/"+envelope+"/duplicate",expected=201)
            copy = call(url,owner,"GET",BASE+"/drafts/"+duplicate["draftId"])["contents"]
            assert copy["regulatedRecords"] and copy["recipients"][0]["signatureMeaning"] == "authorship"
            audit(url,owner,outsider,reader,out)


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary",required=True,type=Path)
    parser.add_argument("--verify-evidence", action="store_true", help="Check all receipts with pyHanko")
    args=parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-enterprise-") as directory:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], Path(directory), args.verify_evidence)
    print("Verified 128 sequential recipients, a PDF larger than 20 MiB, regulated record protection and the audit chain.")
