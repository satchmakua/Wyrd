// ESLint for the editor client's JavaScript (editors/vscode): JSDoc on every function,
// class, and method, with types TypeScript checks (each file's `// @ts-check`, and
// tsconfig.json beside this file). The client's tests are left out, as every language's
// tests are. Run from the repository's root: `npm run --prefix lint lint`.
import jsdoc from "eslint-plugin-jsdoc";

const flavor = jsdoc.configs["flat/recommended-typescript-flavor-error"];

export default [
  { ignores: ["editors/vscode/test/**"] },
  {
    ...flavor,
    files: ["editors/vscode/**/*.js"],
    languageOptions: { sourceType: "commonjs", ecmaVersion: 2022 },
    rules: {
      ...flavor.rules,
      "jsdoc/require-jsdoc": [
        "error",
        { require: { FunctionDeclaration: true, ClassDeclaration: true, MethodDefinition: true } },
      ],
      // A blank line between the description and the tags, as the rest of the code writes it.
      "jsdoc/tag-lines": ["error", "any", { startLines: 1 }],
    },
  },
];
