import { defineCollection } from "astro:content";
import { docsLoader } from "@astrojs/starlight/loaders";
import { docsSchema } from "@astrojs/starlight/schema";
import { z } from "astro/zod";

// A recipe (`by-example/recipes/*.md`, agent-onboarding track D4) carries one more field: `tasks`, the
// plain-word phrases an agent would ask the task as (the Book bundle prints them under the title, so
// search finds the page by them). The schema fails the build on a `tasks` of the wrong shape (not a list
// of three to eight strings). It does not fail on a key it does not know, which Starlight drops silently:
// `bynk-tests/tests/integration/recipes.rs` refuses a misspelt key.
const recipe = z.object({
  tasks: z.array(z.string().min(1)).min(3).max(8).optional(),
});

export const collections = {
  docs: defineCollection({ loader: docsLoader(), schema: docsSchema({ extend: recipe }) }),
};
