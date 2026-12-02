//! Scalable illustrations for the local workspace tour. Only the four named
//! scenes can be requested, and none has access to a user's study material.

const PALETTE: &str = r##"<defs>
  <linearGradient id="enamel" x2="0.8" y2="1"><stop stop-color="#405960"/><stop offset="1" stop-color="#182a30"/></linearGradient>
  <linearGradient id="paper" x2="1" y2="1"><stop stop-color="#edfaf1"/><stop offset=".55" stop-color="#c4e1d4"/><stop offset="1" stop-color="#8eb6a6"/></linearGradient>
  <linearGradient id="edge" x2="0" y2="1"><stop stop-color="#a7d2c1"/><stop offset="1" stop-color="#567d72"/></linearGradient>
  <linearGradient id="mint" x2=".8" y2="1"><stop stop-color="#d8fff1"/><stop offset="1" stop-color="#70c7b1"/></linearGradient>
  <radialGradient id="shade"><stop stop-color="#020a0c" stop-opacity=".66"/><stop offset="1" stop-color="#020a0c" stop-opacity="0"/></radialGradient>
  <pattern id="mesh" width="42" height="24" patternUnits="userSpaceOnUse"><path d="M0 0L42 24M42 0L0 24" fill="none" stroke="#7eafa4" stroke-opacity=".19" stroke-width=".8"/></pattern>
  <radialGradient id="falloff"><stop offset=".3" stop-color="white"/><stop offset="1" stop-color="black"/></radialGradient>
  <mask id="soft-floor"><ellipse cx="320" cy="248" rx="294" ry="98" fill="url(#falloff)"/></mask>
</defs>"##;

// A local workstation and a model module joined by an illuminated cable.
const CONNECT: &str = r##"<ellipse cx="329" cy="279" rx="227" ry="47" fill="url(#shade)"/>
<g stroke-linejoin="round" stroke-linecap="round">
  <path d="M198 216v13q0 10 12 17l64 37q13 8 27 0l105-60q14-8 14-19v-17" fill="none" stroke="#0c1b20" stroke-width="15"/>
  <path d="M198 213v13q0 10 12 17l64 37q13 8 27 0l105-60q14-8 14-19v-17" fill="none" stroke="#638e84" stroke-width="8"/>
  <path d="M198 213v13q0 10 12 17l64 37q13 8 27 0l105-60q14-8 14-19v-17" fill="none" stroke="#bcf3dd" stroke-width="2"/>
  <path d="m109 181 71-41 100 57-72 42-99-57z" fill="#254348" stroke="#759f95"/>
  <path d="m109 181 99 57 72-41v8l-72 42-99-58z" fill="#1a3035" stroke="#62877f"/>
  <g transform="matrix(.93,.535,0,1,130,63)">
    <rect width="143" height="101" x="3" y="4" rx="8" fill="#16272d" stroke="#53766d" stroke-width="2"/>
    <rect width="143" height="101" rx="8" fill="url(#enamel)" stroke="#9bc3b7" stroke-width="2"/>
    <rect x="9" y="10" width="125" height="76" rx="3" fill="#10282d" stroke="#699087"/>
    <path d="m25 43 11 9-11 9m21 0h23" fill="none" stroke="#b6efd8" stroke-width="4"/>
    <path d="M83 33h30M83 43h19M83 53h26" fill="none" stroke="#709f93" stroke-width="3"/>
  </g>
  <path d="m345 119 78-45 78 45-78 46z" fill="url(#enamel)" stroke="#b0dfce" stroke-width="2"/>
  <path d="m345 119 78 46v73l-78-46z" fill="#294448" stroke="#759b92" stroke-width="2"/>
  <path d="m423 165 78-46v73l-78 46z" fill="#182f34" stroke="#61897f" stroke-width="2"/>
  <g fill="none" stroke="#79ae9e" stroke-width="3"><path d="m356 148 51 30m-51-16 51 30m-51-16 37 21"/></g>
  <g transform="matrix(.95,-.55,0,1,437,174)"><rect width="46" height="24" rx="4" fill="#11262a" stroke="#80a999"/><circle cx="12" cy="12" r="4" fill="url(#mint)"/><path d="M23 12h13" stroke="#779b90" stroke-width="3"/></g>
  <g fill="none" stroke="#c4efd9" stroke-width="2.8"><path d="m402 117 21-12 21 12-21 12z"/><path d="m394 120-7 4m18 3-7 4m45-20 7-4m-18-2 7-4"/></g>
</g>"##;

// Three different source formats slide into the same gusseted archive folder.
const NOTES: &str = r##"<ellipse cx="326" cy="281" rx="210" ry="44" fill="url(#shade)"/>
<g stroke-linejoin="round" stroke-linecap="round">
  <path d="m153 170 79-42 52 3 30 11 116-12 21 118-258 35z" fill="#293f44" stroke="#85ad9f" stroke-width="2"/>
  <g transform="translate(181 69) rotate(-13 60 78)">
    <path d="M8 0h79l21 22v134H8q-8 0-8-8V8q0-8 8-8z" fill="url(#paper)" stroke="#d3ece0" stroke-width="2"/>
    <path d="M87 1v22h20" fill="#a1c0b2" stroke="#547d70"/>
    <path d="M16 39h67m-67 12h58m-58 12h68m-68 15h42" fill="none" stroke="#557d70" stroke-width="3"/>
  </g>
  <g transform="translate(283 48) rotate(7 60 90)">
    <rect width="124" height="172" rx="7" fill="#294c50" stroke="#93bcad" stroke-width="2"/>
    <rect x="12" y="14" width="100" height="80" rx="3" fill="#10282e" stroke="#719c8e"/>
    <circle cx="35" cy="35" r="9" fill="#a6d8c5"/><path d="m13 87 29-27 19 12 20-25 30 32v14H13z" fill="#4f8275"/>
    <path d="M16 109h84m-84 12h59" stroke="#8db4a5" stroke-width="3"/>
  </g>
  <g transform="translate(382 98) rotate(17 43 62)">
    <rect width="91" height="125" rx="5" fill="url(#paper)" stroke="#b7dacc" stroke-width="2"/>
    <path d="M13 21h64m-64 14h64m-64 17h64m-64 16h64m-64 16h64m-43-49v49m24-49v49" fill="none" stroke="#648c7d" stroke-width="2"/>
  </g>
  <path d="m157 188 45 11 244-32-17 91-241 34z" fill="#10262c" stroke="#6a9588" stroke-width="2"/>
  <path d="m168 187 68-10 25 12 186-24-17 90-240 35z" fill="url(#enamel)" stroke="#9bc3b1" stroke-width="2"/>
  <path d="m194 279 226-32" stroke="#77a997" stroke-width="2"/>
  <g transform="translate(284 219) rotate(-8)"><rect width="52" height="20" rx="4" fill="#193136" stroke="#79a394"/><path d="M11 10h30" stroke="#b2d7c6" stroke-width="3"/></g>
</g>"##;

// A tilted answer sheet. The filled choice is repeated on the feedback slip.
const PRACTICE: &str = r##"<ellipse cx="337" cy="284" rx="216" ry="44" fill="url(#shade)"/>
<g stroke-linejoin="round" stroke-linecap="round">
  <g transform="matrix(.97,-.16,.19,.97,175,67)">
    <rect x="-8" y="8" width="226" height="216" rx="11" fill="#1b3338" stroke="#628a7c" stroke-width="2"/>
    <rect width="226" height="216" rx="10" fill="url(#paper)" stroke="#def0e6" stroke-width="2"/>
    <path d="M21 26h67m-67 15h167m-167 11h132" stroke="#53776b" stroke-width="4"/>
    <g fill="none" stroke="#72988a" stroke-width="2"><rect x="17" y="71" width="190" height="30" rx="5"/><circle cx="33" cy="86" r="6"/><path d="M49 86h94"/><rect x="17" y="150" width="190" height="30" rx="5"/><circle cx="33" cy="165" r="6"/><path d="M49 165h111"/></g>
    <rect x="17" y="109" width="190" height="33" rx="5" fill="#375d54" stroke="#315047"/>
    <circle cx="33" cy="125" r="7" fill="url(#mint)"/><path d="m29 125 3 3 5-6" stroke="#284d43" stroke-width="2" fill="none"/>
    <path d="M50 125h117" stroke="#c3e4d5" stroke-width="3"/>
    <path d="M22 197h44m8 0h14m8 0h14" stroke="#678c7e" stroke-width="3"/>
  </g>
  <g transform="translate(363 187) rotate(9 63 36)">
    <rect x="3" y="5" width="132" height="71" rx="9" fill="#13272c" stroke="#527669"/>
    <rect width="132" height="71" rx="9" fill="url(#enamel)" stroke="#a0cebb" stroke-width="2"/>
    <circle cx="30" cy="35" r="15" fill="#254139" stroke="#91c8b0" stroke-width="2"/><path d="m22 35 6 6 11-13" fill="none" stroke="#c5efda" stroke-width="3"/>
    <path d="M57 27h51m-51 15h34" stroke="#a1c7b5" stroke-width="3"/>
  </g>
</g>"##;

// A notebook unfolds into a concept map with a pair of recall cards.
const MATERIALS: &str = r##"<ellipse cx="326" cy="280" rx="227" ry="48" fill="url(#shade)"/>
<g stroke-linejoin="round" stroke-linecap="round">
  <path d="m111 167 121-54q42-14 74 9 28-27 69-27l98 16 22 126-118 30q-39 6-67 27-33-16-67-13l-110-9z" fill="#152d32" stroke="#739b8e" stroke-width="2"/>
  <path d="m116 156 121-53q34-12 65 7 26-25 68-25l97 17 22 125-116 31q-36 4-64 27-27-16-67-14l-105-11z" fill="url(#edge)" stroke="#8ab4a2" stroke-width="2"/>
  <path d="m116 149 121-54q34-11 63 7l9 172q-29-15-66-14l-107-11z" fill="url(#paper)" stroke="#c3dfd1" stroke-width="2"/>
  <path d="M300 102q30-24 69-24l97 17 22 121-114 30q-37 5-65 28z" fill="#b4d5c5" stroke="#d2eadd" stroke-width="2"/>
  <path d="m139 157 81-36m-76 50 108-47m-104 61 107-47m-105 62 68-30" fill="none" stroke="#648778" stroke-width="3"/>
  <path d="m174 215 70-29m-66 41 49-19" stroke="#8fae9f" stroke-width="3"/>
  <g fill="none" stroke="#456f60" stroke-width="3"><path d="m378 127 6 33-32 34m32-34 37 12"/></g>
  <g fill="#426f60" stroke="#9ac2ad" stroke-width="2"><circle cx="378" cy="127" r="11"/><circle cx="384" cy="160" r="8"/><circle cx="350" cy="195" r="9"/><circle cx="423" cy="173" r="9"/></g>
  <g transform="translate(404 58) rotate(9)"><rect x="6" y="-6" width="91" height="61" rx="6" fill="#244046" stroke="#729a8d"/><rect width="91" height="61" rx="6" fill="url(#enamel)" stroke="#9ac4b1" stroke-width="2"/><path d="m20 19 13-5 13 6-13 6z" fill="#b2d9c7"/><path d="M18 37h53m-53 9h35" stroke="#83ad9a" stroke-width="2.5"/></g>
  <path d="m296 107 9 167-12-10-8 5-6-155z" fill="#5e9f8a"/>
</g>"##;

pub(crate) fn art(path: &str) -> Option<String> {
    let (title, scene) = match path {
        "/guide-art/connect.svg" => ("A workstation connected to a model module", CONNECT),
        "/guide-art/notes.svg" => (
            "Documents, an image and a spreadsheet in a source folder",
            NOTES,
        ),
        "/guide-art/practice.svg" => (
            "An answer sheet with a checked response and feedback",
            PRACTICE,
        ),
        "/guide-art/materials.svg" => (
            "An open study notebook with a concept map and recall cards",
            MATERIALS,
        ),
        _ => return None,
    };
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 360" role="img" aria-labelledby="caption"><title id="caption">{title}</title>{PALETTE}<path d="M28 145h584v203H28z" fill="url(#mesh)" mask="url(#soft-floor)"/>{scene}</svg>"##
    ))
}
