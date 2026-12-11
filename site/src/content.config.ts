import { defineCollection } from "astro:content";
import { docsLoader } from "@astrojs/starlight/loaders";
import { docsSchema } from "@astrojs/starlight/schema";
import { z } from "astro/zod";

// A recipe (`by-example/recipes/*.md`, agent-onboarding track D4) carries two more fields: `tasks`, the
// plain-word phrases an agent would ask the task as (the Book bundle prints them under the title, so
// search finds the page by them), and, for a testing recipe, `anchor`, the example suite its test
// code is checked against. Declared here so a typo or a non-list fails the build.
const recipe = z.object({
  tasks: z.array(z.string().min(1)).min(3).max(8).optional(),
  anchor: z.string().min(1).optional(),
});

export const collections = {
  docs: defineCollection({ loader: docsLoader(), schema: docsSchema({ extend: recipe }) }),
};
