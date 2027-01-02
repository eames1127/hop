<script setup lang="ts">
import { nextTick, ref } from "vue";

import { diagnoseHost, errorMessage } from "../api";
import type { Diagnosis, DiagnosisOutcome } from "../types";

const props = defineProps<{
	name: string;
}>();

const OUTCOME_LABELS: Record<DiagnosisOutcome, string> = {
	passed: "Passed",
	warning: "Check",
	failed: "Failed",
	skipped: "Skipped",
};

const diagnosis = ref<Diagnosis | null>(null);
const failure = ref<string | null>(null);
const running = ref(false);
const copied = ref(false);
const open = ref(false);
const checkedAt = ref<string | null>(null);
const dialog = ref<HTMLElement | null>(null);

// Focus has to be inside the dialog, or Esc would close the details panel behind it.
async function show(): Promise<void> {
	open.value = true;
	// A check still running from before is shown rather than doubled.
	if (!running.value) {
		void run();
	}

	await nextTick();
	dialog.value?.focus();
}

async function run(): Promise<void> {
	diagnosis.value = null;
	failure.value = null;
	copied.value = false;
	running.value = true;
	try {
		diagnosis.value = await diagnoseHost(props.name);
	}
	catch (error) {
		failure.value = errorMessage(error);
	}
	finally {
		checkedAt.value = new Date().toLocaleTimeString();
		running.value = false;
	}
}

async function copy(command: string): Promise<void> {
	try {
		await navigator.clipboard.writeText(command);
		copied.value = true;
	}
	catch (error) {
		failure.value = errorMessage(error);
	}
}
</script>

<template>
	<button
		type="button"
		class="button doctor__open"
		@click="show"
	>
		Why won't it connect?
	</button>
	<Teleport to="body">
		<div
			v-if="open"
			class="overlay"
			@click.self="open = false"
			@keydown.esc.stop="open = false"
		>
			<div
				ref="dialog"
				class="dialog doctor"
				role="dialog"
				aria-modal="true"
				aria-labelledby="doctor-title"
				tabindex="-1"
			>
				<h2 id="doctor-title">
					Connection to {{ name }}
				</h2>
				<p
					class="muted small"
					role="status"
				>
					{{ running ? "Checking the connection…" : `Checked at ${checkedAt}` }}
				</p>
				<div class="doctor__body">
					<p
						v-if="failure"
						class="error-text"
						role="alert"
					>
						{{ failure }}
					</p>
					<template v-if="diagnosis">
						<ol class="doctor__steps">
							<li
								v-for="step in diagnosis.steps"
								:key="step.title"
								class="doctor__step"
								:class="`doctor__step--${step.outcome}`"
							>
								<strong>
									{{ step.title }}: {{ OUTCOME_LABELS[step.outcome] }}
								</strong>
								<span>{{ step.message }}</span>
							</li>
						</ol>
						<div
							v-if="diagnosis.fixCommand"
							class="doctor__fix"
						>
							<code>{{ diagnosis.fixCommand }}</code>
							<button
								type="button"
								class="button button--small"
								@click="copy(diagnosis.fixCommand)"
							>
								{{ copied ? "Copied" : "Copy" }}
							</button>
						</div>
						<details v-if="diagnosis.output">
							<summary>What ssh printed</summary>
							<pre class="doctor__output">{{ diagnosis.output }}</pre>
						</details>
					</template>
				</div>
				<div class="dialog__actions">
					<button
						type="button"
						class="button"
						:disabled="running"
						@click="run"
					>
						Run again
					</button>
					<button
						type="button"
						class="button button--primary"
						@click="open = false"
					>
						Close
					</button>
				</div>
			</div>
		</div>
	</Teleport>
</template>
