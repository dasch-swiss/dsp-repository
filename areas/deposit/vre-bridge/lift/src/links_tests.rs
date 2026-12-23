use std::collections::BTreeSet;

use crate::links::LeftOutTargets;
use crate::model::{self, kb, nn};
use crate::snapshot::Read;
use crate::snapshot::tests::{Fixture, onto, plain};

const HIDDEN: &str = "http://rdfh.ch/0803/klgiWmWdh6NRiBlLpwCeWw";
const HIDDEN_ARK: &str = "https://ark.dasch.swiss/ark:/72163/1/0803/klgiWmWdh6NRiBlLpwCeWwi";
const DASHED: &str = "http://rdfh.ch/0803/cmfk1DMHRBiR4-_6HXpEFA";
const DASHED_ARK: &str = "http://ark.dasch.swiss/ark:/72163/1/0803/cmfk1DMHRBiR4=_6HXpEFAn";
const SHOWN: &str = "http://rdfh.ch/0803/LVUfcrmikDZJTDjz47sOoQ";
const SHOWN_ARK: &str = "https://ark.dasch.swiss/ark:/72163/1/0803/LVUfcrmikDZJTDjz47sOoQW";
const VALUE: &str = "http://rdfh.ch/0803/LVUfcrmikDZJTDjz47sOoQ/values/B944WbFo3gFHfnpdDXMGpQ";
const UUID: &str = "hiqtpoeRkSIn1ApuWmgcnQ";

fn targets() -> LeftOutTargets {
    let mut f = Fixture::new();
    for resource in [HIDDEN, DASHED, SHOWN] {
        f.resource(resource, "Page", "p");
    }
    f.add(SHOWN, &onto("hasDescription"), nn(VALUE));
    f.add(VALUE, model::RDF_TYPE, nn(kb::TEXT_VALUE));
    f.add(VALUE, kb::VALUE_HAS_UUID, plain(UUID));
    let read = Read::of(f.dump()).unwrap();
    let selection = crate::selection::select(&read.index, &read.subjects);
    let (selection, _) = selection.without(
        &read.index,
        &read.subjects,
        &BTreeSet::from([HIDDEN.to_owned(), DASHED.to_owned()]),
        &BTreeSet::from([VALUE.to_owned()]),
    );
    LeftOutTargets::of(&read.index, &selection)
}

#[test]
fn an_iri_or_ark_of_a_left_out_item_is_a_target() {
    let targets = targets();
    for link in [
        HIDDEN,
        &format!(" {HIDDEN}\n"),
        &format!("{HIDDEN}/values/AnyValueOfIt"),
        VALUE,
        HIDDEN_ARK,
        &format!("{HIDDEN_ARK}.20220119T101727886178Z"),
        &format!("{HIDDEN_ARK}/hiqtpoeRkSIn1ApuWmgcnQf"),
        &format!("{HIDDEN_ARK}/hiqtpoeRkSIn1ApuWmgcnQf.20220119T101727886178Z"),
        "ark:/72163/1/0803/klgiWmWdh6NRiBlLpwCeWwi",
        DASHED_ARK,
        &format!("{SHOWN_ARK}/{UUID}f"),
    ] {
        assert!(targets.has(link), "{link}");
    }
}

#[test]
fn any_other_link_is_no_target() {
    let targets = targets();
    for link in [
        "",
        SHOWN,
        SHOWN_ARK,
        &format!("{SHOWN}/values/Other"),
        &format!("{SHOWN_ARK}/LVUfcrmikDZJTDjz47sOoQW"),
        &format!("{HIDDEN}x"),
        &format!("siehe {HIDDEN}"),
        &format!("siehe {HIDDEN_ARK}"),
        "https://app.dasch.swiss/resource/0803/klgiWmWdh6NRiBlLpwCeWw",
        "https://ark.dasch.swiss/ark:/72163/1",
        "https://ark.dasch.swiss/ark:/72163/1/0803",
        "https://ark.dasch.swiss/ark:/72163/1/0803/",
        "https://ark.dasch.swiss/ark:/72163/0803-klgiWmWdh6NRiBlLpwCeWw-i",
        "https://ark.dasch.swiss/ark:/72163/1/0804/klgiWmWdh6NRiBlLpwCeWwi",
    ] {
        assert!(!targets.has(link), "{link}");
    }
}

#[test]
fn a_link_to_a_left_out_item_gives_way_to_its_content() {
    let targets = targets();
    for (xml, unlinked) in [
        (
            format!("<t>a <a class='x' href=\"{HIDDEN}\">b <i>c</i></a> d</t>"),
            "<t>a b <i>c</i> d</t>".to_owned(),
        ),
        (
            format!("<t><a href=\"{SHOWN}\">x<a href='{HIDDEN_ARK}'>y</a></a></t>"),
            format!("<t><a href=\"{SHOWN}\">xy</a></t>"),
        ),
        (format!("<t>a<a href=\"{HIDDEN}\"/>b</t>"), "<t>ab</t>".to_owned()),
        (
            format!("<t><a href='{}'>x</a></t>", HIDDEN.replace('/', "&#47;")),
            "<t>x</t>".to_owned(),
        ),
        (
            format!("\u{FEFF}<t>é<a href=\"{HIDDEN}\">x</a></t>"),
            "\u{FEFF}<t>éx</t>".to_owned(),
        ),
    ] {
        assert_eq!(targets.unlink(&xml), unlinked);
    }
}

#[test]
fn another_attribute_that_is_such_a_link_is_removed() {
    let xml = format!("<t><ref n='&quot;1\"' target=\"{HIDDEN}\" key=\"k\">x</ref><img src=\"{VALUE}\"/></t>");
    assert_eq!(targets().unlink(&xml), "<t><ref n='&quot;1\"' key=\"k\">x</ref><img/></t>");
}

#[test]
fn xml_without_such_a_link_is_carried_byte_for_byte() {
    let targets = targets();
    for xml in [
        "<?xml version=\"1.0\"?>\n<t  a = 'x'>Ohne&#160;&nbsp;Verweis<br />\r\n<![CDATA[<]]></t>".to_owned(),
        format!("\u{FEFF}<t a='&nbsp;'>éab <a href=\"{SHOWN}\">{HIDDEN}</a><!-- {HIDDEN} --></t>"),
        format!("<t title=\"siehe {HIDDEN}\">{HIDDEN_ARK}</t>"),
    ] {
        assert_eq!(targets.unlink(&xml), xml);
    }
}

#[test]
fn xml_that_does_not_parse_is_carried_as_it_is() {
    let targets = targets();
    for xml in [
        format!("<t><a href=\"{HIDDEN}\">x"),
        format!("<t><a href=\"{HIDDEN}\">x</t></a>"),
        format!("<t><a href=\"{HIDDEN}\">x</a><b c=d></b></t>"),
    ] {
        assert_eq!(targets.unlink(&xml), xml);
    }
}
