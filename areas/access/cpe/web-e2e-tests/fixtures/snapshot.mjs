import * as fs from "node:fs";
import * as path from "node:path";

const KITES = Array.from({ length: 30 }, (_, index) => {
  const number = index + 1;
  return {
    id: `kite-${pad(number)}`,
    name: `Kite ${pad((number * 7) % 31)}`,
    description: number <= 15 ? "Made of silk." : "Made of paper.",
    year: 1900 + number,
    span: 200 - number,
    shape: ["sled", "delta", "box"][number % 3],
    mark: number % 5 === 0 ? "special" : "plain",
    workshop: `w${pad(((number - 1) % 18) + 1)}`,
  };
});

const RDF = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDFS = "http://www.w3.org/2000/01/rdf-schema#";
const DAO = "https://ontology.dasch.swiss/dao#";
const SKOS = "http://www.w3.org/2004/02/skos/core#";
const KITE = "http://www.knora.org/ontology/0001/kites#";

function pad(number) {
  return String(number).padStart(2, "0");
}

const iri = (value) => `<${value}>`;
const text = (value) => JSON.stringify(value);
const integer = (value) =>
  `"${value}"^^<http://www.w3.org/2001/XMLSchema#integer>`;

const node = (id) => `http://rdfh.ch/lists/0001/${id}`;

const quads = [];
const quad = (subject, predicate, object) =>
  quads.push(
    `${iri(subject)} ${iri(predicate)} ${object} <urn:dsp:project:0001> .`,
  );

for (const id of new Set(
  KITES.flatMap(({ shape, mark, workshop }) => [shape, mark, workshop]),
)) {
  quad(node(id), `${RDF}type`, iri(`${SKOS}Concept`));
  quad(node(id), `${SKOS}prefLabel`, text(id));
}

for (const kite of KITES) {
  const resource = `http://rdfh.ch/0001/${kite.id}`;
  quad(resource, `${RDF}type`, iri(`${DAO}Resource`));
  quad(resource, `${RDFS}label`, text(kite.id));
  quad(resource, `${DAO}sourceClass`, iri(`${KITE}Kite`));

  const value = (property, predicate, object) => {
    const id = `${kite.id}-${property}`;
    const subject = `urn:dsp:value:${id}`;
    quad(resource, `${KITE}${property}`, iri(subject));
    quad(subject, `${RDF}type`, iri(`${DAO}Value`));
    quad(subject, `${DAO}sourceProperty`, iri(`${KITE}${property}`));
    quad(subject, `${DAO}valueHasUUID`, text(id));
    quad(subject, predicate, object);
  };
  value("hasName", `${RDF}value`, text(kite.name));
  value("hasDescription", `${RDF}value`, text(kite.description));
  value("hasYear", `${RDF}value`, integer(kite.year));
  value("hasSpan", `${RDF}value`, integer(kite.span));
  value("hasShape", `${DAO}sourceListNode`, iri(node(kite.shape)));
  value("hasMark", `${DAO}sourceListNode`, iri(node(kite.mark)));
  value("hasWorkshop", `${DAO}sourceListNode`, iri(node(kite.workshop)));

  const image = `urn:dsp:representation:${kite.id}`;
  quad(resource, `${DAO}hasRepresentation`, iri(image));
  quad(image, `${RDF}type`, iri(`${DAO}Representation`));
  quad(
    image,
    `${DAO}representationType`,
    iri(`${DAO}StillImageRepresentation`),
  );
  quad(image, `${DAO}internalFilename`, text(`image-${kite.id}.jpx`));
  quad(image, `${DAO}dimX`, integer(300));
  quad(image, `${DAO}dimY`, integer(400));
}

const project = path.join(import.meta.dirname, "sync/0001");
const { generation } = JSON.parse(
  fs.readFileSync(path.join(project, ".ready"), "utf8"),
);
fs.mkdirSync(path.join(project, generation), { recursive: true });
fs.writeFileSync(
  path.join(project, generation, "snapshot.nq"),
  `${quads.join("\n")}\n`,
);
