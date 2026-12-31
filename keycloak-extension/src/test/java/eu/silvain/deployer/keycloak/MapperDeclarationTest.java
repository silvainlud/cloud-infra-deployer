package eu.silvain.deployer.keycloak;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.fasterxml.jackson.databind.JsonNode;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.util.ArrayList;
import java.util.List;
import java.util.ServiceLoader;
import org.junit.jupiter.api.Test;
import org.keycloak.protocol.ProtocolMapper;
import org.keycloak.provider.ProviderConfigProperty;
import org.keycloak.representations.idm.ConfigPropertyRepresentation;
import org.keycloak.representations.idm.ProtocolMapperTypeRepresentation;

/**
 * Ce que Keycloak publie pour ce mapper dans {@code /admin/serverinfo} (clé {@code protocolMapperTypes["openid-connect"]}),
 * que la console lit pour « Add mapper → By configuration ». La construction reprend celle de ServerInfoAdminResource.
 */
class MapperDeclarationTest {

    private static ProtocolMapper mapper() {
        for (ProtocolMapper m : ServiceLoader.load(ProtocolMapper.class)) {
            if (m instanceof DeployerAccessMapper) return m;
        }
        throw new AssertionError("DeployerAccessMapper n'est pas déclaré dans META-INF/services/org.keycloak.protocol.ProtocolMapper");
    }

    @Test
    void leMapperEstDeclareEtSesMetadonneesSontCompletes() {
        ProtocolMapper m = mapper();
        assertEquals("deployer-access-mapper", m.getId());
        assertEquals("openid-connect", m.getProtocol());
        assertNotNull(m.getDisplayType());
        assertNotNull(m.getDisplayCategory());
        assertNotNull(m.getHelpText());
        assertFalse(m.getConfigProperties().isEmpty());
        for (ProviderConfigProperty p : m.getConfigProperties()) {
            assertNotNull(p.getName());
            assertNotNull(p.getType());
        }
    }

    @Test
    void lEntreeDeServerInfoSeSerialiseSansValeurAbsente() throws Exception {
        ProtocolMapper m = mapper();
        ProtocolMapperTypeRepresentation type = new ProtocolMapperTypeRepresentation();
        type.setId(m.getId());
        type.setName(m.getDisplayType());
        type.setHelpText(m.getHelpText());
        type.setCategory(m.getDisplayCategory());
        List<ConfigPropertyRepresentation> props = new ArrayList<>();
        for (ProviderConfigProperty p : m.getConfigProperties()) {
            ConfigPropertyRepresentation r = new ConfigPropertyRepresentation();
            r.setName(p.getName());
            r.setLabel(p.getLabel());
            r.setType(p.getType());
            r.setHelpText(p.getHelpText());
            r.setDefaultValue(p.getDefaultValue());
            r.setOptions(p.getOptions());
            r.setSecret(p.isSecret());
            props.add(r);
        }
        type.setProperties(props);
        JsonNode json = new ObjectMapper().readTree(new ObjectMapper().writeValueAsString(type));
        assertEquals("deployer-access-mapper", json.get("id").asText());
        assertEquals("Token mapper", json.get("category").asText());
        assertTrue(json.get("properties").size() >= 2);
        assertEquals("deployer.client.id", json.get("properties").get(0).get("name").asText());
    }
}
