"""Checks the specification: the schemas are valid JSON Schema 2020-12, the fixtures follow them,
and the OpenAPI document is valid OpenAPI 3.1 with its schema references resolved.

    pip install jsonschema openapi-spec-validator
    python scripts/check-spec.py

With PRESSJET_INSPECTION_REPORTS naming the directory the engine tests kept their inspection
reports in, it also validates each of them against inspection.schema.json:

    PRESSJET_INSPECTION_REPORTS=/tmp/reports cargo test -p pressjet-engine inspect::
    PRESSJET_INSPECTION_REPORTS=/tmp/reports python scripts/check-spec.py
"""

import json
import os
import pathlib
import sys

import jsonschema
from referencing import Registry, Resource
from openapi_spec_validator import validate
from openapi_spec_validator.readers import read_from_filename

SPEC = pathlib.Path(__file__).resolve().parent.parent / "spec"

# defects.document.json is absent on purpose: it holds a keyword the document schema refuses, which
# is one of the defects its report must name.
FIXTURES = {
    "invoice.document.json": "document.schema.json",
    "lease.document.json": "document.schema.json",
    "verified.document.json": "document.schema.json",
    "typography.document.json": "document.schema.json",
    "paint.document.json": "document.schema.json",
    "charts.document.json": "document.schema.json",
    "terms.flow.json": "flow.schema.json",
    "defects.report.json": "check.schema.json",
}


def expand(value, root):
    """Expands the fixture-local shorthand: an object whose only member is "$ref" is replaced by the
    top-level value of that name. Replaced values are not expanded again."""
    if isinstance(value, dict):
        if list(value) == ["$ref"]:
            return root[value["$ref"]]
        return {key: expand(item, root) for key, item in value.items()}
    if isinstance(value, list):
        return [expand(item, root) for item in value]
    return value


def without_future_field(value):
    if isinstance(value, dict):
        return {k: without_future_field(v) for k, v in value.items() if k != "futureField"}
    if isinstance(value, list):
        return [without_future_field(v) for v in value]
    return value


def check_signing_wire(specification) -> None:
    """Every case of the shared signing fixture follows the OpenAPI schemas: the request against the
    operation's request body, the response against its answer for that status (or the problem)."""
    root = json.loads((SPEC / "fixtures/signing/wire.json").read_text())
    components = specification["components"]

    def resolve(node):
        while isinstance(node, dict) and "$ref" in node and node["$ref"].startswith("#/components/"):
            target = components
            for part in node["$ref"].split("/")[2:]:
                target = target[part]
            node = target
        return node

    def validate(instance, schema, where):
        full = {**schema, "components": components}
        jsonschema.Draft202012Validator(full).validate(without_future_field(instance))
        print(f"signing wire: {where} follows the schema")

    for case in root["cases"]:
        operation = specification["paths"][case["path"]]["post"]
        status = case.get("status", 200)
        where = f"{case['name']} ({case['path']})"
        body = resolve(operation["requestBody"])["content"]["application/json"]["schema"]
        validate(expand(case["request"], root), body, f"{where} request")
        response = expand(case["response"], root)
        if status == 200:
            schema = resolve(operation["responses"]["200"])["content"]["application/json"]["schema"]
        else:
            assert str(status) in operation["responses"], f"{where}: {status} is not documented"
            schema = components["schemas"]["Problem"]
            assert response["status"] == status, f"{where}: problem status differs"
            suffix = "#" + response["code"].replace("_", "-")
            assert response["type"].endswith(suffix), f"{where}: type must end with {suffix}"
            assert response["title"], f"{where}: title is empty"
        validate(response, schema, f"{where} response")


def check_inspection_reports() -> None:
    """The golden inspections follow inspection.schema.json once the timings they leave out are put
    back, and so does every report the engine tests kept in PRESSJET_INSPECTION_REPORTS."""
    check = json.loads((SPEC / "check.schema.json").read_text())
    schema = json.loads((SPEC / "inspection.schema.json").read_text())
    jsonschema.Draft202012Validator.check_schema(schema)
    registry = Registry().with_resource(check["$id"], Resource.from_contents(check))
    validator = jsonschema.Draft202012Validator(schema, registry=registry)
    for path in sorted((SPEC / "fixtures/inspection").glob("*.inspection.json")):
        golden = json.loads(path.read_text())
        assert "timings" not in golden, f"{path.name} leaves its timings out"
        validator.validate({**golden, "timings": {"totalMs": 0, "phases": []}})
        print(f"{path.name} follows inspection.schema.json")

    directory = os.environ.get("PRESSJET_INSPECTION_REPORTS")
    if not directory:
        return
    reports = sorted(pathlib.Path(directory).glob("*.json"))
    assert reports, f"no inspection reports in {directory}"
    for path in reports:
        try:
            validator.validate(json.loads(path.read_text()))
        except jsonschema.ValidationError as error:
            raise SystemExit(f"{path.name}: {error.message} at {error.json_path}") from error
    print(f"{len(reports)} inspection reports the engine tests kept follow inspection.schema.json")


def main() -> int:
    for fixture, schema_name in FIXTURES.items():
        schema = json.loads((SPEC / schema_name).read_text())
        jsonschema.Draft202012Validator.check_schema(schema)
        document = json.loads((SPEC / "fixtures" / fixture).read_text())
        jsonschema.Draft202012Validator(schema).validate(document)
        print(f"{fixture} follows {schema_name}")

    native = json.loads((SPEC / "document.schema.json").read_text())
    registry = Registry().with_resource(native["$id"], Resource.from_contents(native))
    template = json.loads((SPEC / "template.schema.json").read_text())
    jsonschema.Draft202012Validator.check_schema(template)
    validator = jsonschema.Draft202012Validator(template, registry=registry)
    for path in sorted((SPEC.parent / "sdks/typescript/templates").glob("*.json")):
        validator.validate(json.loads(path.read_text()))
        print(f"{path.name} follows template.schema.json")

    check_inspection_reports()

    specification, base_uri = read_from_filename(str(SPEC / "openapi.yaml"))
    validate(specification, base_uri=base_uri)
    print("openapi.yaml is valid OpenAPI")

    check_signing_wire(specification)

    return 0


if __name__ == "__main__":
    sys.exit(main())
