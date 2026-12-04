#!/usr/bin/env python3
"""Verify reminder delivery and cancellation on a disposable signing database."""
import argparse
import os
from pathlib import Path
import re
import runpy
import shutil
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
CLOUD = runpy.run_path(str(ROOT / "scripts/check-cloud-signing.py"))
NATIVE = CLOUD["FIXTURES"]
call, process, send = (CLOUD[name] for name in ("call", "process", "send"))
INVITE, ENVELOPES = (CLOUD[name] for name in ("INVITE", "ENVELOPES"))
make_sql = runpy.run_path(str(ROOT / "scripts/check-pilot-scenarios.py"))["make_sql"]


def run(binary, database, container, out):
    templates = out / "templates"
    templates.mkdir()
    shutil.copyfile(ROOT / "examples/signing/servicio.template.json", templates / "servicio.template.json")
    env, sender, _ = CLOUD["environment"](out, database)
    sql = make_sql(database, container)
    invite = "Agreement ready for your signature"
    reminder = "Reminder: Agreement waiting for your response"
    addresses = {"cliente": "first@example.test", "empresa": "second@example.test"}
    with process(binary, "serve", env, out) as url:
        template = call(url, sender, "GET", "/cloud/v1/templates")[0]
        doc = send(url, sender, "/cloud/v1/documents:render", {
            "templateId": template["id"], "templateSha256": template["sha256"],
            "data": {"clausulas": "Agreement with an automatic reminder."},
        }, "reminder-document")
        body = {"documents": [CLOUD["reference"](doc)], "reminderAfterMinutes": 1,
                "recipients": [{"role": role, "email": address, "kind": "signer", "stage": stage}
                               for stage, (role, address) in enumerate(addresses.items(), 1)]}
        error = send(url, sender, ENVELOPES, body, "reminders-disabled", 409)
        assert error["error"]["code"] == "email_delivery_disabled"
    env["PRESSJET_SIGNING_EMAIL"] = "local"
    with process(binary, "serve", env, out) as url, NATIVE["inbox"]() as inbox:
        mail_env = NATIVE["mail_environment"](env, url, inbox)
        ui = f"http://{url[0]}:{url[1]}/sign"
        assert send(url, sender, ENVELOPES, body | {"reminderAfterMinutes": 0}, "invalid", 422)["error"][
            "code"] == "invalid_reminder_delay"
        opened = send(url, sender, ENVELOPES, body, "reminders")
        envelope = opened["envelopeId"]
        assert re.fullmatch(r"[A-Za-z0-9_-]{22,64}", envelope)
        path = f"{ENVELOPES}/{envelope}"
        draft = call(url, sender, "POST", path + "/duplicate", expected=201)
        assert draft["contents"]["reminderAfterMinutes"] == 1

        def participants():
            return call(url, sender, "GET", path)["participants"]

        def make_due():
            sql("UPDATE signing_notifications n SET claim_until = clock_timestamp() "
                "FROM signing_participants p WHERE n.participant_id = p.id AND n.kind = 'reminder' "
                f"AND p.envelope_id = '{envelope}'")

        with process(binary, "mail", mail_env, out):
            first = inbox.token(addresses["cliente"], invite, ui)
            for _ in range(80):
                status = participants()
                if status[0]["invitationEmailStatus"] == "accepted":
                    break
                time.sleep(.025)
            assert status[0]["invitationEmailStatus"] == "accepted"
            assert status[0]["reminderEmailStatus"] == "scheduled" and "reminderEmailStatus" not in status[1]
        make_due()
        with process(binary, "mail", mail_env, out):
            assert inbox.token(addresses["cliente"], reminder, ui) == first
            for _ in range(80):
                events = call(url, sender, "GET", path + "/events")["events"]
                sent = [event["data"] for event in events if event["type"] == "reminded"]
                if sent:
                    break
                time.sleep(.025)
            assert len(sent) == 1 and sent[0]["role"] == "cliente" and sent[0]["automatic"] is True
            assert participants()[0]["reminderEmailStatus"] == "accepted"
            call(url, first, "POST", INVITE, CLOUD["decision"](url, first))
            second = inbox.token(addresses["empresa"], invite, ui)
            assert participants()[1]["reminderEmailStatus"] == "scheduled"
            call(url, second, "POST", INVITE, CLOUD["decision"](url, second))
            assert participants()[1]["reminderEmailStatus"] == "skipped"
            make_due()
            inbox.quiet()
            statuses = call(url, sender, "GET", path + "/events")["events"]
            assert [event["type"] for event in statuses].count("reminded") == 1

            manual = send(url, sender, ENVELOPES, body, "manual-instead")
            manual_path = f"{ENVELOPES}/{manual['envelopeId']}"
            manual_token = inbox.token(addresses["cliente"], invite, ui)
            call(url, sender, "POST", manual_path + "/recipients/cliente/remind")
            assert inbox.token(addresses["cliente"], invite, ui) == manual_token
            status = call(url, sender, "GET", manual_path)["participants"][0]
            assert status["reminderEmailStatus"] == "skipped"
            events = call(url, sender, "GET", manual_path + "/events")["events"]
            assert [event["data"].get("automatic") for event in events if event["type"] == "reminded"] == [None]
    print("Verified stage-based reminders, recovery across mail restart and cancellation after signing.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--database-container")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="pressjet-reminders-") as out:
        run(args.binary.resolve(), os.environ["PRESSJET_SIGNING_DATABASE_URL"], args.database_container, Path(out))
