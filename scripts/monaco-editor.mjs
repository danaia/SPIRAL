import { languages } from "monaco-editor/esm/vs/editor/editor.main.js";
import { conf, language as html } from "monaco-editor/esm/vs/basic-languages/html/html.js";

export * from "monaco-editor/esm/vs/editor/editor.main.js";

languages.register({ id: "vue", extensions: [".vue"], aliases: ["Vue", "vue"] });
languages.setLanguageConfiguration("vue", conf);
languages.setMonarchTokensProvider("vue", {
  ...html,
  tokenPostfix: ".vue",
  tokenizer: {
    ...html.tokenizer,
    root: [
      [/<!DOCTYPE/, "metatag", "@doctype"],
      [/<!--/, "comment", "@comment"],
      [/\{\{/, { token: "delimiter", next: "@interpolation", nextEmbedded: "javascript" }],
      [/(<)(script)(?=[\s/>]|$)/, ["delimiter", { token: "tag", next: "@blockTag.script.javascript" }]],
      [/(<)(style)(?=[\s/>]|$)/, ["delimiter", { token: "tag", next: "@blockTag.style.css" }]],
      [/(<\/?)([\w-]+(?::[\w-]+)?)/, ["delimiter", { token: "tag", next: "@otherTag" }]],
      [/</, "delimiter"],
      [/[^<{]+/, ""],
      [/\{/, ""],
    ],
    otherTag: [
      [/(?:v-[\w-]+(?::(?:\[[^\]\s]+\]|[\w-]+))?|[:@#.](?:\[[^\]\s]+\]|[\w-]+))(?:\.[\w-]+)*/, "keyword"],
      [/[\w-]+:[\w-]+/, "attribute.name"],
      ...html.tokenizer.otherTag,
    ],
    blockTag: [
      // Keep the selected language in the state across multiline opening tags.
      [/(lang)(\s*)(=)(\s*)("tsx?"|'tsx?'|tsx?)(?=[\s/>]|$)/,
        ["attribute.name", "", "delimiter", "", { token: "attribute.value", switchTo: "@blockTag.$S2.typescript" }]],
      [/(lang)(\s*)(=)(\s*)("scss"|'scss'|scss)(?=[\s/>]|$)/,
        ["attribute.name", "", "delimiter", "", { token: "attribute.value", switchTo: "@blockTag.$S2.scss" }]],
      [/(lang)(\s*)(=)(\s*)("less"|'less'|less)(?=[\s/>]|$)/,
        ["attribute.name", "", "delimiter", "", { token: "attribute.value", switchTo: "@blockTag.$S2.less" }]],
      [/\/>/, "delimiter", "@pop"],
      [/>/, { token: "delimiter", switchTo: "@$S2Embedded", nextEmbedded: "$S3" }],
      { include: "@otherTag" },
    ],
    scriptEmbedded: [
      [/<\/script\s*>/, { token: "@rematch", next: "@pop", nextEmbedded: "@pop" }],
    ],
    styleEmbedded: [
      [/<\/style\s*>/, { token: "@rematch", next: "@pop", nextEmbedded: "@pop" }],
    ],
    interpolation: [
      [/\}\}(?!\})/, { token: "delimiter", next: "@pop", nextEmbedded: "@pop" }],
    ],
  },
});
