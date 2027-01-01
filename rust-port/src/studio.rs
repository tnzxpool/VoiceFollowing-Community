//! Source, result and engine for supported single-track operations.
//! A filter runs the normal separator on the chosen stem, not the original mix.
use serde_json::Value;

pub const FILTERS: &[(&str, &str, &str)] = &[
    ("drums","drums","cpu6"),
    ("other","harmonica","studio-harmonica"),
    ("other","accordion","studio-accordion"),
    ("other","organ","studio-organ"),
    ("other","synth","studio-synth"),
    ("other","guitar","studio-guitar"),
    ("guitar","guitar","studio-guitar"),
    ("other","piano","studio-piano"),
    ("piano","piano","studio-piano"),
    ("drums","percussion","studio-percussion"),
    ("other","percussion","studio-percussion"),
    ("other","wind","studio-wind"),
    ("other","woodwind","studio-woodwind"),
    ("wind","woodwind","studio-woodwind"),
    ("other","brass","studio-brass"),
    ("wind","brass","studio-brass"),
    ("other","violin","studio-violin"),
    ("strings","violin","studio-violin"),
    ("other","viola","studio-viola"),
    ("strings","viola","studio-viola"),
    ("other","cello","studio-cello"),
    ("strings","cello","studio-cello"),
    ("other","doublebass","studio-doublebass"),
    ("strings","doublebass","studio-doublebass"),
    ("other","flute","studio-flute"),
    ("wind","flute","studio-flute"),
    ("woodwind","flute","studio-flute"),
    ("other","oboe","studio-oboe"),
    ("wind","oboe","studio-oboe"),
    ("woodwind","oboe","studio-oboe"),
    ("other","clarinet","studio-clarinet"),
    ("wind","clarinet","studio-clarinet"),
    ("woodwind","clarinet","studio-clarinet"),
    ("other","bassoon","studio-bassoon"),
    ("wind","bassoon","studio-bassoon"),
    ("woodwind","bassoon","studio-bassoon"),
    ("other","saxophone","studio-saxophone"),
    ("wind","saxophone","studio-saxophone"),
    ("woodwind","saxophone","studio-saxophone"),
    ("other","trumpet","studio-trumpet"),
    ("wind","trumpet","studio-trumpet"),
    ("brass","trumpet","studio-trumpet"),
    ("other","trombone","studio-trombone"),
    ("wind","trombone","studio-trombone"),
    ("brass","trombone","studio-trombone"),
    ("other","tuba","studio-tuba"),
    ("wind","tuba","studio-tuba"),
    ("brass","tuba","studio-tuba"),
    ("other","frenchhorn","studio-frenchhorn"),
    ("wind","frenchhorn","studio-frenchhorn"),
    ("brass","frenchhorn","studio-frenchhorn"),
    ("drums","kick","studio-kick"),
    ("drums","snare","studio-snare"),
    ("drums","toms","studio-toms"),
    ("drums","hh","studio-hh"),
    ("drums","congas","studio-congas"),
    ("other","congas","studio-congas"),
    ("drums","tambourine","studio-tambourine"),
    ("other","tambourine","studio-tambourine"),
    ("drums","timpani","studio-timpani"),
    ("other","timpani","studio-timpani"),
    ("other","electricguitar","studio-electricguitar"),
    ("guitar","electricguitar","studio-electricguitar"),
    ("other","acousticguitar","studio-acousticguitar"),
    ("guitar","acousticguitar","studio-acousticguitar"),
    ("other","strings","studio-strings"),
    ("vocals","choir","studio-choir"),
    ("drums","drums","studio-drums"),
    ("other","piano","cpu6"),
    ("other","guitar","cpu6"),
    ("bass","bass","cpu6"),
    ("vocals","vocals","cpu6"),
    ("guitar","guitar","cpu6"),
    ("piano","piano","cpu6"),
];

pub fn filter<'a>(request:&'a Value, model:&str) -> Result<(Option<&'a str>,Option<&'a str>),String> {
    let source = &request["sourceRole"];
    let result = &request["targetRole"];
    if !model.starts_with("studio-") && source.is_null() && result.is_null() {return Ok((None,None))}
    if let (Some(a),Some(b))=(source.as_str(),result.as_str()) {
        if FILTERS.contains(&(a,b,model)) {return Ok((Some(a),Some(b)))}
    }
    Err("Filtro non disponibile per questa traccia e questo modello".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn restrict_inputs_and_preserve_mix_requests() {
        assert_eq!(filter(&json!({}),"cpu6").unwrap(),(None,None));
        for &(src,dst,model) in FILTERS {
            let item=json!({"sourceRole":src,"targetRole":dst});
            assert_eq!(filter(&item,model).unwrap(),(Some(src),Some(dst)));
            assert!(filter(&item,"scnet_int8").is_err());
        }
        for item in [json!({"sourceRole":"other"}),json!({"targetRole":"piano"}),
            json!({"sourceRole":"../source","targetRole":"guitar"}),json!({"sourceRole":"drums","targetRole":"piano"})]{
            assert!(filter(&item,"cpu6").is_err());
        }
    }
}
